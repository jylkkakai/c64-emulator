//! The running machine and the files it was started with.

use crate::disks::{Disks, replace};
use c64_core::cartridge::Cartridge;
use c64_core::drive::{ROM_SIZE, blank_d64};
use c64_core::machine::{C64, Chips};
use c64_core::memory::Roms;
use c64_core::tape::Tape;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const NO_ROM: &str = "Disks need the drive's ROM, dos1541.bin";

/// What the machine is made of.
pub struct Hardware {
    pub chips: Chips,
    pub roms: Roms,
    pub drive: Option<Box<[u8; ROM_SIZE]>>,
}

pub struct Session {
    pub c64: C64,
    /// For drives 8 and 9.
    disks: [Disks; 2],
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

/// Creates an empty disk, and returns its file.
fn create_disk(folder: &Path) -> Result<PathBuf, String> {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    let time = time.map_or(0, |time| time.as_millis());
    // Two letters that differ from those of other disks.
    let id = [time / 26 % 26, time % 26].map(|n| b'A' + n as u8);
    create_file(folder, "disk", "d64", |number| {
        blank_d64(&format!("disk {number}"), id)
    })
}

/// Creates a file with a number that isn't used yet. `content` gets the number.
fn create_file(
    folder: &Path,
    kind: &str,
    extension: &str,
    content: impl Fn(u32) -> Vec<u8>,
) -> Result<PathBuf, String> {
    for number in 1..1000 {
        let file = folder.join(format!("{kind}{number}.{extension}"));
        // This never overwrites a file.
        let mut output = match std::fs::File::create_new(&file) {
            Ok(output) => output,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", name(&file))),
        };
        output
            .write_all(&content(number))
            .map_err(|e| format!("{}: {e}", name(&file)))?;
        return Ok(file);
    }
    Err(format!("There are too many {kind}s already"))
}

fn check_disks(files: &[PathBuf]) -> Result<(), String> {
    for file in files {
        if kind(file)? != Kind::Disk {
            return Err(format!("{} is not a disk", name(file)));
        }
    }
    Ok(())
}

fn read_tape(file: &Path) -> Result<Tape, String> {
    let mut tape = Tape::from_image(&read(file)?).map_err(|e| format!("{}: {e}", name(file)))?;
    tape.write_protected = std::fs::metadata(file).is_ok_and(|m| m.permissions().readonly());
    Ok(tape)
}

impl Session {
    /// Switches on a new machine and starts the files: at most one program and one cartridge,
    /// and any number of disks and tapes. If there are disks for drive 9, it is connected.
    pub fn start(
        hardware: &Hardware,
        files: &[PathBuf],
        disks_9: &[PathBuf],
    ) -> Result<Self, String> {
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
        check_disks(disks_9)?;
        if hardware.drive.is_none() && !(disks.is_empty() && disks_9.is_empty()) {
            return Err(NO_ROM.into());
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
        let disks = [Disks::new(disks), Disks::new(disks_9.to_vec())];
        let disk = disks[0].load()?;
        // The drive needs time to start up, so this comes before the program.
        if let (Some(disk), Some(rom)) = (disks[1].load()?, &hardware.drive) {
            c64.connect_drive(rom.clone());
            c64.memory.drives[1].insert(Some(disk));
        }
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
        match (disk, c64.memory.drives.first_mut()) {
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

    /// Replaces the disks in drive 8 (index 0) or 9 (index 1), which is connected if necessary.
    pub fn insert_disks(
        &mut self,
        hardware: &Hardware,
        index: usize,
        files: &[PathBuf],
    ) -> Result<String, String> {
        check_disks(files)?;
        let disks = Disks::new(files.to_vec());
        let disk = disks.load()?;
        self.connect_drive(hardware, index)?;
        let drive = &mut self.c64.memory.drives[index];
        self.disks[index].save(drive)?;
        drive.insert(disk);
        self.disks[index] = disks;
        Ok(self.disk_message(index))
    }

    fn connect_drive(&mut self, hardware: &Hardware, index: usize) -> Result<(), String> {
        let rom = hardware.drive.as_ref().ok_or(NO_ROM)?;
        while self.c64.memory.drives.len() <= index {
            self.c64.connect_drive(rom.clone());
        }
        Ok(())
    }

    /// Creates an empty disk next to the game, and puts it in drive 8 (index 0) or 9 (index 1).
    pub fn new_disk(&mut self, hardware: &Hardware, index: usize) -> Result<String, String> {
        self.connect_drive(hardware, index)?;
        let file = create_disk(self.state.parent().unwrap_or(Path::new("")))?;
        self.disks[index].add(file, &mut self.c64.memory.drives[index])?;
        Ok(format!("New {}", self.disk_message(index).to_lowercase()))
    }

    fn disk_message(&self, index: usize) -> String {
        let drive = if index == 0 {
            "Disk"
        } else {
            "Disk in drive 9"
        };
        format!("{drive}: {}", self.disks[index].name())
    }

    /// The disks of drive 9, for starting over.
    pub fn disks_9(&self) -> Vec<PathBuf> {
        self.disks[1].files().to_vec()
    }

    /// Replaces the disks or tapes but lets the machine run on.
    pub fn insert(&mut self, hardware: &Hardware, files: &[PathBuf]) -> Result<String, String> {
        if files.iter().all(|file| kind(file) == Ok(Kind::Tape)) {
            self.save_tape()?;
            let tape = files.first().map(|file| read_tape(file)).transpose()?;
            self.c64.memory.datasette.insert(tape);
            self.tapes = files.to_vec();
            self.tape = 0;
            return Ok(format!("Tape: {}", self.tape_name()));
        }
        self.insert_disks(hardware, 0, files)
    }

    /// Changes to the next disk in drive 9.
    pub fn next_in_drive_9(&mut self) -> Result<Option<String>, String> {
        let changed = match self.c64.memory.drives.get_mut(1) {
            Some(drive) => self.disks[1].next(drive)?,
            None => false,
        };
        Ok(changed.then(|| self.disk_message(1)))
    }

    /// Changes to the next disk, or the next tape if there is only one disk or none. Returns
    /// what to tell the user, if anything happened.
    pub fn next(&mut self) -> Result<Option<String>, String> {
        if let Some(drive) = self.c64.memory.drives.first_mut()
            && self.disks[0].next(drive)?
        {
            return Ok(Some(self.disk_message(0)));
        }
        if self.tapes.len() < 2 {
            return Ok(None);
        }
        self.save_tape()?;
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

    /// The name of the disk in drive 8, or else the tape's.
    fn media_name(&self) -> String {
        match self.disks[0].name() {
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
        self.save_tape()?;
        Ok(if playing { "Tape: play" } else { "Tape: stop" }.into())
    }

    /// Presses RECORD and PLAY, or STOP if it was recording.
    pub fn record_tape(&mut self) -> Result<String, String> {
        let datasette = &mut self.c64.memory.datasette;
        if datasette.is_recording() {
            return self.play_tape();
        }
        datasette.start_recording()?;
        Ok(format!("Recording on {}", self.tape_name()))
    }

    /// Creates an empty tape next to the game, and puts it in the recorder.
    pub fn new_tape(&mut self) -> Result<String, String> {
        self.save_tape()?;
        let timing = self.c64.chips().timing();
        let tape = Tape::blank(timing.mains_hz == 60);
        let folder = self.state.parent().unwrap_or(Path::new(""));
        let file = create_file(folder, "tape", "tap", |_| tape.to_image())?;
        let place = (self.tape + 1).min(self.tapes.len());
        self.tapes.insert(place, file);
        self.tape = place;
        self.c64.memory.datasette.insert(Some(tape));
        Ok(format!("New tape: {}", self.tape_name()))
    }

    /// Writes what was recorded back to the tape's file.
    fn save_tape(&mut self) -> Result<(), String> {
        if let (Some(file), Some(tape)) =
            (self.tapes.get(self.tape), self.c64.memory.datasette.tape())
            && tape.changed()
        {
            replace(file, &tape.to_image())
                .map_err(|e| format!("Changes to {} are not saved: {e}", name(file)))?;
            tape.mark_saved();
        }
        Ok(())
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

    /// Writes what the program changed on disks, the tape or the cartridge back to their files.
    pub fn save_media(&mut self) -> Result<(), String> {
        self.save_tape()?;
        for (disks, drive) in self.disks.iter().zip(&mut self.c64.memory.drives) {
            disks.save(drive)?;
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
        let note = format!("{}\n{}", self.media_name(), self.disks[1].name());
        let data = self.c64.save_state(&note);
        replace(&self.state, &data).map_err(|e| format!("Not saved: {e}"))?;
        Ok(format!("Saved {}", name(&self.state)))
    }

    pub fn load_state(&mut self) -> Result<String, String> {
        if !self.state.exists() {
            return Err("Nothing saved yet".into());
        }
        let data = read(&self.state)?;
        let error = |e| format!("Not loaded: {e}");
        let note = self.c64.load_state(&data).map_err(error)?;
        let (saved_with, disk_9) = note.split_once('\n').unwrap_or((&note, ""));
        if let Some(drive) = self.c64.memory.drives.get_mut(1)
            && disk_9 != self.disks[1].name()
            && !self.disks[1].change_to(disk_9, drive)?
        {
            return Ok(format!("Loaded. It was saved with {disk_9} in drive 9"));
        }
        if saved_with != self.media_name() {
            let found = match self.c64.memory.drives.first_mut() {
                Some(drive) => self.disks[0].change_to(saved_with, drive)?,
                None => false,
            };
            if !found && !self.change_tape(saved_with)? {
                return Ok(match saved_with {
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
        self.save_tape()?;
        let tape = read_tape(&self.tapes[index])?;
        self.c64.memory.datasette.swap(tape);
        self.tape = index;
        Ok(true)
    }

    /// The end of the window's title: the disk and the drive's light, or the tape.
    pub fn title(&self) -> String {
        let light = |index: usize| {
            let drive = self.c64.memory.drives.get(index);
            drive.is_some_and(|drive| drive.light())
        };
        let light_8 = if light(0) { " [disk]" } else { "" };
        let drive_9 = match self.disks[1].name().as_str() {
            "" => String::new(),
            disk if light(1) => format!(" - 9: {disk} [disk]"),
            disk => format!(" - 9: {disk}"),
        };
        let datasette = &self.c64.memory.datasette;
        let tape = match datasette.percent() {
            Some(_) if datasette.is_recording() => " [recording]".into(),
            Some(percent) if datasette.is_playing() => format!(" [tape {percent}%]"),
            _ => String::new(),
        };
        match self.media_name().as_str() {
            "" => format!("{light_8}{drive_9}"),
            media => format!(" - {media}{light_8}{tape}{drive_9}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use c64_core::drive::Disk;

    #[test]
    fn new_disks_never_replace_files() {
        let folder = std::env::temp_dir().join(format!("c64-new-disk-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("disk1.d64"), "precious").unwrap();
        let created = [create_disk(&folder), create_disk(&folder)].map(Result::unwrap);
        let contents = created.each_ref().map(|file| std::fs::read(file).unwrap());
        let old = std::fs::read(folder.join("disk1.d64")).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(created.map(|file| name(&file)), ["disk2.d64", "disk3.d64"]);
        assert_eq!(old, b"precious");
        assert!(contents.iter().all(|data| Disk::from_image(data).is_ok()));
    }
}
