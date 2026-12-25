//! File access shared by the programs, which the core leaves out.

use c64_core::memory::Roms;
use c64_core::video::{FRAME_HEIGHT, FRAME_WIDTH, PALETTE};
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

/// The ROM folder to use when none is given: `roms` if it has ROMs, otherwise `roms/open`.
pub fn default_rom_folder() -> PathBuf {
    let own = PathBuf::from("roms");
    if own.join("kernal.bin").exists() {
        own
    } else {
        own.join("open")
    }
}

/// Loads `basic.bin`, `kernal.bin` and `chargen.bin`.
pub fn load_roms(folder: &Path) -> Result<Roms, String> {
    fn load<const N: usize>(folder: &Path, name: &str) -> Result<Box<[u8; N]>, String> {
        let path = folder.join(name);
        let data = std::fs::read(&path).map_err(|e| {
            format!(
                "{}: {e}\nSee the ROMs section in README.md.",
                path.display()
            )
        })?;
        let size = data.len();
        data.into_boxed_slice()
            .try_into()
            .map_err(|_| format!("{} is {size} bytes instead of {N}", path.display()))
    }
    Ok(Roms {
        basic: load(folder, "basic.bin")?,
        kernal: load(folder, "kernal.bin")?,
        character: load(folder, "chargen.bin")?,
    })
}

/// Saves a frame of colour numbers as a PNG with the C64 palette.
pub fn save_png(path: &Path, frame: &[u8]) -> Result<(), String> {
    let error = |e: String| format!("{}: {e}", path.display());
    let file = File::create(path).map_err(|e| error(e.to_string()))?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(file),
        FRAME_WIDTH as u32,
        FRAME_HEIGHT as u32,
    );
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_palette(
        PALETTE
            .iter()
            .flat_map(|c| c.to_be_bytes()[1..].to_vec())
            .collect::<Vec<u8>>(),
    );
    let mut writer = encoder.write_header().map_err(|e| error(e.to_string()))?;
    writer
        .write_image_data(frame)
        .map_err(|e| error(e.to_string()))
}
