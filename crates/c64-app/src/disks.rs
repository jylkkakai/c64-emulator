//! The disks to use in a drive. One is in it; Page Down puts in the next one.

use c64_core::drive::{Disk, Drive};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Disks {
    files: Vec<PathBuf>,
    current: usize,
}

impl Disks {
    pub fn new(files: Vec<PathBuf>) -> Self {
        Disks { files, current: 0 }
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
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

    /// Changes to the next disk, if there is more than one. Returns whether it did.
    pub fn next(&mut self, drive: &mut Drive) -> Result<bool, String> {
        if self.files.len() < 2 {
            return Ok(false);
        }
        self.save(drive)?;
        let next = (self.current + 1) % self.files.len();
        drive.insert(self.load_file(next)?);
        self.current = next;
        Ok(true)
    }

    /// Puts a new file, which comes after the current one in the list, in the drive.
    pub fn add(&mut self, file: PathBuf, drive: &mut Drive) -> Result<(), String> {
        self.save(drive)?;
        let place = (self.current + 1).min(self.files.len());
        self.files.insert(place, file);
        self.current = place;
        drive.insert(self.load()?);
        Ok(())
    }

    /// Puts in the disk with this name without the drive noticing, for a state that was saved
    /// with it. Returns whether it is one of ours.
    pub fn change_to(&mut self, name: &str, drive: &mut Drive) -> Result<bool, String> {
        let Some(index) = self.files.iter().position(|file| file_name(file) == name) else {
            return Ok(false);
        };
        self.save(drive)?;
        if let (Some(old), Some(new)) = (drive.disk(), self.load_file(index)?) {
            *old = new;
            self.current = index;
        }
        Ok(true)
    }

    /// Writes the disk back to its file if the program changed it.
    pub fn save(&self, drive: &mut Drive) -> Result<(), String> {
        let (Some(file), Some(disk)) = (self.files.get(self.current), drive.disk()) else {
            return Ok(());
        };
        if !disk.changed() {
            return Ok(());
        }
        let image = disk
            .to_image()
            .and_then(|data| match replace(file, &data) {
                Ok(()) => Ok(data),
                Err(e) => Err(e.to_string()),
            })
            .map_err(|e| format!("Changes to {} are not saved: {e}", file.display()))?;
        disk.mark_saved(image);
        Ok(())
    }

    /// The current disk's file name, or nothing.
    pub fn name(&self) -> String {
        self.files
            .get(self.current)
            .map_or(String::new(), |file| file_name(file))
    }
}

fn file_name(file: &Path) -> String {
    file.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Replaces a file in one step, so that a failure can't leave half a file.
pub fn replace(file: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut temporary = file.as_os_str().to_owned();
    temporary.push(".new");
    std::fs::write(&temporary, data)?;
    std::fs::rename(&temporary, file)
}
