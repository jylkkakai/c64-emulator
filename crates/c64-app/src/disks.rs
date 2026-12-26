//! The disks given on the command line. One is in the drive; Page Down puts in the next one.

use c64_core::drive::{Disk, Drive};
use std::path::{Path, PathBuf};

pub struct Disks {
    files: Vec<PathBuf>,
    current: usize,
}

impl Disks {
    pub fn new(files: Vec<PathBuf>) -> Self {
        Disks { files, current: 0 }
    }

    /// Reads the current disk's file.
    pub fn load(&self) -> Result<Option<Disk>, String> {
        self.load_file(self.current)
    }

    fn load_file(&self, index: usize) -> Result<Option<Disk>, String> {
        let Some(file) = self.files.get(index) else {
            return Ok(None);
        };
        let error = |e: String| format!("{}: {e}", file.display());
        let data = std::fs::read(file).map_err(|e| error(e.to_string()))?;
        let mut disk = Disk::from_image(&data).map_err(error)?;
        let read_only = std::fs::metadata(file).is_ok_and(|m| m.permissions().readonly());
        disk.write_protected = read_only || !disk.can_be_saved();
        Ok(Some(disk))
    }

    /// Changes to the next disk, if there is more than one.
    pub fn next(&mut self, drive: &mut Drive) -> Result<(), String> {
        if self.files.len() < 2 {
            return Ok(());
        }
        self.save(drive)?;
        let next = (self.current + 1) % self.files.len();
        drive.insert(self.load_file(next)?);
        self.current = next;
        Ok(())
    }

    /// Writes the disk back to its file if the program changed it.
    pub fn save(&self, drive: &mut Drive) -> Result<(), String> {
        let (Some(file), Some(disk)) = (self.files.get(self.current), drive.disk()) else {
            return Ok(());
        };
        if !disk.changed() {
            return Ok(());
        }
        disk.to_d64()
            .and_then(|data| replace(file, &data).map_err(|e| e.to_string()))
            .map_err(|e| format!("Changes to {} are not saved: {e}", file.display()))?;
        disk.mark_saved();
        Ok(())
    }

    pub fn title(&self) -> String {
        match self.files.get(self.current).and_then(|f| f.file_name()) {
            Some(name) => format!(" - {}", name.to_string_lossy()),
            None => String::new(),
        }
    }
}

/// Replaces a file in one step, so that a failure can't leave half a file.
pub fn replace(file: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut temporary = file.as_os_str().to_owned();
    temporary.push(".new");
    std::fs::write(&temporary, data)?;
    std::fs::rename(&temporary, file)
}
