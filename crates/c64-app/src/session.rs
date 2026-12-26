//! The running machine and the files it was started with.

use crate::disks::{Disks, replace};
use c64_core::cartridge::Cartridge;
use c64_core::cia::CiaModel;
use c64_core::drive::ROM_SIZE;
use c64_core::machine::C64;
use c64_core::memory::Roms;
use std::path::{Path, PathBuf};

pub struct RomSet {
    pub roms: Roms,
    pub drive: Option<Box<[u8; ROM_SIZE]>>,
}

pub struct Session {
    pub c64: C64,
    disks: Disks,
    cartridge: Option<PathBuf>,
    /// Where the machine's state is saved.
    state: PathBuf,
}

#[derive(PartialEq)]
enum Kind {
    Program,
    Disk,
    Cartridge,
}

fn kind(file: &Path) -> Result<Kind, String> {
    let extension = file.extension().unwrap_or_default().to_string_lossy();
    match extension.to_lowercase().as_str() {
        "prg" => Ok(Kind::Program),
        "d64" | "g64" => Ok(Kind::Disk),
        "crt" => Ok(Kind::Cartridge),
        _ => Err(format!("{}: not a .prg, .d64, .g64 or .crt", name(file))),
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

impl Session {
    /// Switches on a new machine and starts the files: at most one program and one cartridge,
    /// and any number of disks.
    pub fn start(roms: &RomSet, files: &[PathBuf]) -> Result<Self, String> {
        let (mut program, mut cartridge, mut disks) = (None, None, Vec::new());
        for file in files {
            let previous = match kind(file)? {
                Kind::Disk => {
                    disks.push(file.clone());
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
        if roms.drive.is_none() && !disks.is_empty() {
            return Err("Disks need the drive's ROM, dos1541.bin".into());
        }

        let mut state = match cartridge.or(program).or(disks.first()) {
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
        let mut c64 = C64::new(roms.roms.clone(), inserted, CiaModel::Mos6526);
        if let Some(rom) = &roms.drive {
            c64.connect_drive(rom.clone());
        }
        let disks = Disks::new(disks);
        let disk = disks.load()?;
        // A cartridge may have its own menu or game, so it is left to the user what to load.
        let insert_only = program.is_some() || cartridge.is_some();
        match (disk, &mut c64.memory.drive) {
            (Some(disk), Some(drive)) if insert_only => {
                drive.insert(Some(disk));
            }
            (Some(disk), _) => c64.start_disk(disk)?,
            (None, _) => {}
        }
        if let Some(file) = program {
            let error = |e| format!("{}: {e}", name(file));
            c64.start_prg(&read(file)?).map_err(error)?;
        }
        Ok(Session {
            c64,
            disks,
            cartridge: cartridge.cloned(),
            state: state.into(),
        })
    }

    /// Replaces the disks but lets the machine run on.
    pub fn insert_disks(&mut self, files: &[PathBuf]) -> Result<String, String> {
        for file in files {
            if kind(file)? != Kind::Disk {
                return Err(format!("{} is not a disk", name(file)));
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

    /// Changes to the next disk. Returns what to tell the user, if anything happened.
    pub fn next_disk(&mut self) -> Result<Option<String>, String> {
        let Some(drive) = &mut self.c64.memory.drive else {
            return Ok(None);
        };
        let changed = self.disks.next(drive)?;
        Ok(changed.then(|| format!("Disk: {}", self.disks.name())))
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
        let data = self.c64.save_state(&self.disks.name());
        replace(&self.state, &data).map_err(|e| format!("Not saved: {e}"))?;
        Ok(format!("Saved {}", name(&self.state)))
    }

    pub fn load_state(&mut self) -> Result<String, String> {
        if !self.state.exists() {
            return Err("Nothing saved yet".into());
        }
        let data = read(&self.state)?;
        let error = |e| format!("Not loaded: {e}");
        let disk = self.c64.load_state(&data).map_err(error)?;
        if disk != self.disks.name() {
            let drive = self.c64.memory.drive.as_mut();
            let found = match drive {
                Some(drive) => self.disks.change_to(&disk, drive)?,
                None => false,
            };
            if !found {
                return Ok(match disk.as_str() {
                    "" => "Loaded. It was saved without a disk".into(),
                    disk => format!("Loaded. It was saved with {disk}"),
                });
            }
        }
        Ok(format!("Loaded {}", name(&self.state)))
    }

    /// The end of the window's title: the disk, and the drive's light.
    pub fn title(&self) -> String {
        let light = match &self.c64.memory.drive {
            Some(drive) if drive.light() => " [disk]",
            _ => "",
        };
        match self.disks.name().as_str() {
            "" => light.into(),
            disk => format!(" - {disk}{light}"),
        }
    }
}
