//! File access shared by the programs, which the core leaves out.

use c64_core::drive::ROM_SIZE;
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

/// Loads `dos1541.bin` from the ROM folder, if it is there.
pub fn load_drive_rom(folder: &Path) -> Result<Option<Box<[u8; ROM_SIZE]>>, String> {
    let path = folder.join("dos1541.bin");
    if !path.exists() {
        return Ok(None);
    }
    let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let size = data.len();
    let rom = data.into_boxed_slice().try_into();
    rom.map(Some)
        .map_err(|_| format!("{} is {size} bytes instead of {ROM_SIZE}", path.display()))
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

/// Saves sound (one channel, values from -1 to 1) as a 16-bit WAV file.
pub fn save_wav(path: &Path, sample_rate: u32, samples: &[f32]) -> Result<(), String> {
    let size = samples.len() as u32 * 2;
    let mut data = Vec::with_capacity(44 + size as usize);
    data.extend(b"RIFF");
    data.extend((36 + size).to_le_bytes());
    data.extend(b"WAVEfmt ");
    data.extend(16u32.to_le_bytes());
    // Uncompressed, one channel.
    data.extend([1, 0, 1, 0]);
    data.extend(sample_rate.to_le_bytes());
    data.extend((sample_rate * 2).to_le_bytes());
    data.extend([2, 0, 16, 0]);
    data.extend(b"data");
    data.extend(size.to_le_bytes());
    for &sample in samples {
        data.extend(((sample * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))
}
