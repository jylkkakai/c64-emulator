//! The running machine and the files it was started with.

use crate::disks::{Disks, replace};
use c64_core::cartridge::Cartridge;
use c64_core::drive::ROM_SIZE;
use c64_core::machine::{C64, Chips};
use c64_core::memory::Roms;
use c64_core::tape::Tape;
use std::path::{Path, PathBuf};

/// What the machine is made of.
pub struct Hardware {
    pub chips: Chips,
    pub roms: Roms,
    pub drive: Option<Box<[u8; ROM_SIZE]>>,
}

pub struct Session {
    pub c64: C64,
    disks: Disks,
    tapes: Vec<PathBuf>,
    /// The tape in the recorder, an index into `tapes`.
    tape: usize,
    cartridge: Option<PathBuf>,
    /// Where the machine's state is saved.
    state: PathBuf,
}

#[derive(PartialEq, Debug)]
enum Kind {
    Program,
    Disk,
    Tape,
    Cartridge,
}

fn kind(file: &Path) -> Result<Kind, String> {
    let extension = file.extension().unwrap_or_default().to_string_lossy();
    match extension.to_lowercase().as_str() {
        "prg" | "t64" => Ok(Kind::Program),
        "tap" => Ok(Kind::Tape),
        "d64" | "g64" => Ok(Kind::Disk),
        "crt" => Ok(Kind::Cartridge),
        _ => Err(format!(
            "{}: not a .prg, .t64, .tap, .d64, .g64 or .crt",
            name(file)
        )),
    }
}

/// A file's name without its folder.
fn name(file: &Path) -> String {
    file.file_name()
        .unwrap_or(file.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn read(file: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(file).map_err(|e| format!("{}: {e}", name(file)))
}

fn read_tape(file: &Path) -> Result<Tape, String> {
    Tape::from_image(&read(file)?).map_err(|e| format!("{}: {e}", name(file)))
}

impl Session {
    /// Switches on a new machine and starts the files: at most one program and one cartridge,
    /// and any number of disks and tapes.
    pub fn start(hardware: &Hardware, files: &[PathBuf]) -> Result<Self, String> {
        let (mut program, mut cartridge) = (None, None);
        let (mut disks, mut tapes) = (Vec::new(), Vec::new());
        for file in files {
            let previous = match kind(file)? {
                Kind::Disk => {
                    disks.push(file.clone());
                    None
                }
                Kind::Tape => {
                    tapes.push(file.clone());
                    None
                }
                Kind::Program => program.replace(file),
                Kind::Cartridge => cartridge.replace(file),
            };
            if let Some(previous) = previous {
                return Err(format!(
                    "{} and {} can't be used together",
                    name(previous),
                    name(file)
                ));
            }
        }
        if hardware.drive.is_none() && !disks.is_empty() {
            return Err("Disks need the drive's ROM, dos1541.bin".into());
        }

        let mut state = match cartridge.or(program).or(disks.first()).or(tapes.first()) {
            Some(file) => file.clone().into_os_string(),
            None => "c64".into(),
        };
        state.push(".state");

        let inserted = match cartridge {
            Some(file) => {
                let error = |e| format!("{}: {e}", name(file));
                Some(Cartridge::from_crt(&read(file)?).map_err(error)?)
            }
            None => None,
        };
        let mut c64 = C64::new(hardware.roms.clone(), inserted, hardware.chips);
        if let Some(rom) = &hardware.drive {
            c64.connect_drive(rom.clone());
        }
        let disks = Disks::new(disks);
        let disk = disks.load()?;
        // A cartridge may have its own menu or game, so it is left to the user what to load.
        let insert_only = program.is_some() || cartridge.is_some();
        if let Some(file) = tapes.first() {
            let tape = read_tape(file)?;
            if insert_only || disk.is_some() {
                c64.memory.datasette.insert(Some(tape));
            } else {
                c64.start_tape(tape)?;
            }
        }
        match (disk, &mut c64.memory.drive) {
            (Some(disk), Some(drive)) if insert_only => {
                drive.insert(Some(disk));
            }
            (Some(disk), _) => c64.start_disk(disk)?,
            (None, _) => {}
        }
        if let Some(file) = program {
            let error = |e| format!("{}: {e}", name(file));
            let mut prg = read(file)?;
            if prg.starts_with(b"C64") {
                prg = c64_files::prg_from_t64(&prg).map_err(error)?;
            }
            c64.start_prg(&prg).map_err(error)?;
        }
        Ok(Session {
            c64,
            disks,
            tapes,
            tape: 0,
            cartridge: cartridge.cloned(),
            state: state.into(),
        })
    }

    /// Replaces the disks or tapes but lets the machine run on.
    pub fn insert(&mut self, files: &[PathBuf]) -> Result<String, String> {
        if files.iter().all(|file| kind(file) == Ok(Kind::Tape)) {
            let tape = files.first().map(|file| read_tape(file)).transpose()?;
            self.c64.memory.datasette.insert(tape);
            self.tapes = files.to_vec();
            self.tape = 0;
            return Ok(format!("Tape: {}", self.tape_name()));
        }
        for file in files {
            if kind(file)? != Kind::Disk {
                return Err(format!("{} can't be inserted", name(file)));
            }
        }
        let drive = self.c64.memory.drive.as_mut();
        let drive = drive.ok_or("Disks need the drive's ROM, dos1541.bin")?;
        self.disks.save(drive)?;
        let disks = Disks::new(files.to_vec());
        drive.insert(disks.load()?);
        self.disks = disks;
        Ok(format!("Disk: {}", self.disks.name()))
    }

    /// Changes to the next disk, or the next tape if there is only one disk or none. Returns
    /// what to tell the user, if anything happened.
    pub fn next(&mut self) -> Result<Option<String>, String> {
        if let Some(drive) = &mut self.c64.memory.drive
            && self.disks.next(drive)?
        {
            return Ok(Some(format!("Disk: {}", self.disks.name())));
        }
        if self.tapes.len() < 2 {
            return Ok(None);
        }
        let next = (self.tape + 1) % self.tapes.len();
        let tape = read_tape(&self.tapes[next])?;
        self.c64.memory.datasette.insert(Some(tape));
        self.tape = next;
        Ok(Some(format!("Tape: {}", self.tape_name())))
    }

    fn tape_name(&self) -> String {
        self.tapes
            .get(self.tape)
            .map_or(String::new(), |file| name(file))
    }

    /// The disk's name, or else the tape's.
    fn media_name(&self) -> String {
        match self.disks.name() {
            disk if disk.is_empty() => self.tape_name(),
            disk => disk,
        }
    }

    /// Presses PLAY or STOP on the tape recorder.
    pub fn play_tape(&mut self) -> Result<String, String> {
        let datasette = &mut self.c64.memory.datasette;
        let playing = !datasette.is_playing();
        if playing && datasette.percent().is_none() {
            return Err("There is no tape".into());
        }
        datasette.set_playing(playing);
        Ok(if playing { "Tape: play" } else { "Tape: stop" }.into())
    }

    /// Winds the tape by seconds, or to the beginning.
    pub fn wind_tape(&mut self, seconds: Option<i32>) -> Result<String, String> {
        let datasette = &mut self.c64.memory.datasette;
        match seconds {
            Some(seconds) => datasette.wind(seconds),
            None => datasette.rewind(),
        }
        let percent = datasette.percent().ok_or("There is no tape")?;
        Ok(format!("Tape at {percent}%"))
    }

    /// Writes what the program changed on the disk or cartridge back to their files.
    pub fn save_media(&mut self) -> Result<(), String> {
        if let Some(drive) = &mut self.c64.memory.drive {
            self.disks.save(drive)?;
        }
        if let (Some(file), Some(cartridge)) = (&self.cartridge, &mut self.c64.memory.cartridge)
            && cartridge.changed()
        {
            cartridge
                .to_crt()
                .and_then(|data| replace(file, &data).map_err(|e| e.to_string()))
                .map_err(|e| format!("Changes to {} are not saved: {e}", name(file)))?;
            cartridge.mark_saved();
        }
        Ok(())
    }

    pub fn save_state(&mut self) -> Result<String, String> {
        // A state fits the disk as it was at that moment.
        self.save_media()?;
        let data = self.c64.save_state(&self.media_name());
        replace(&self.state, &data).map_err(|e| format!("Not saved: {e}"))?;
        Ok(format!("Saved {}", name(&self.state)))
    }

    pub fn load_state(&mut self) -> Result<String, String> {
        if !self.state.exists() {
            return Err("Nothing saved yet".into());
        }
        let data = read(&self.state)?;
        let error = |e| format!("Not loaded: {e}");
        let saved_with = self.c64.load_state(&data).map_err(error)?;
        if saved_with != self.media_name() {
            let drive = self.c64.memory.drive.as_mut();
            let found = match drive {
                Some(drive) => self.disks.change_to(&saved_with, drive)?,
                None => false,
            };
            if !found && !self.change_tape(&saved_with)? {
                return Ok(match saved_with.as_str() {
                    "" => "Loaded. It was saved without a disk".into(),
                    name => format!("Loaded. It was saved with {name}"),
                });
            }
        }
        Ok(format!("Loaded {}", name(&self.state)))
    }

    /// Puts in the tape with this name, at the place where the recorder is. Returns whether it
    /// is one of ours.
    fn change_tape(&mut self, wanted: &str) -> Result<bool, String> {
        let Some(index) = self.tapes.iter().position(|file| name(file) == wanted) else {
            return Ok(false);
        };
        let tape = read_tape(&self.tapes[index])?;
        self.c64.memory.datasette.swap(tape);
        self.tape = index;
        Ok(true)
    }

    /// The end of the window's title: the disk and the drive's light, or the tape.
    pub fn title(&self) -> String {
        let light = match &self.c64.memory.drive {
            Some(drive) if drive.light() => " [disk]",
            _ => "",
        };
        let datasette = &self.c64.memory.datasette;
        let tape = match datasette.percent() {
            Some(percent) if datasette.is_playing() => format!(" [tape {percent}%]"),
            _ => String::new(),
        };
        match self.media_name().as_str() {
            "" => light.into(),
            media => format!(" - {media}{light}{tape}"),
        }
    }
}
