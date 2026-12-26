//! File access shared by the programs, which the core leaves out.

use c64_core::drive::ROM_SIZE;
use c64_core::memory::Roms;
use c64_core::video::{FRAME_WIDTH, PALETTE};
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

/// Takes the first program out of a `.t64` file, as a `.prg` file.
pub fn prg_from_t64(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 0x40 || !data.starts_with(b"C64") {
        return Err("not a .t64 file".into());
    }
    // Entries of 32 bytes follow the header. Used ones begin with 1.
    let entry = data[0x40..]
        .as_chunks::<0x20>()
        .0
        .iter()
        .take(u16::from_le_bytes([data[0x22], data[0x23]]).into())
        .find(|entry| entry[0] == 1)
        .ok_or("the .t64 file has no program")?;
    let start = u16::from_le_bytes([entry[2], entry[3]]);
    let end = u16::from_le_bytes([entry[4], entry[5]]);
    let offset = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
    let content = data
        .get(offset..)
        .filter(|content| !content.is_empty())
        .ok_or("the .t64 file is incomplete")?;
    // Many of these files have a wrong end address, but then it is always this one.
    let size = match (end, end.wrapping_sub(start)) {
        (0xC3C6, _) => content.len(),
        (_, size) => size.into(),
    };
    let size = size.min(content.len()).min(0x10000 - start as usize);
    Ok([&start.to_le_bytes(), &content[..size]].concat())
}

/// Saves a frame of colour numbers as a PNG with the C64 palette.
pub fn save_png(path: &Path, frame: &[u8]) -> Result<(), String> {
    let error = |e: String| format!("{}: {e}", path.display());
    let file = File::create(path).map_err(|e| error(e.to_string()))?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(file),
        FRAME_WIDTH as u32,
        (frame.len() / FRAME_WIDTH) as u32,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn t64(end: u16) -> Vec<u8> {
        let mut data = b"C64 tape image file".to_vec();
        data.resize(0x80, 0);
        data[0x22] = 2;
        // The first entry is unused.
        data[0x60..0x68].copy_from_slice(&[1, 0x82, 1, 8, end as u8, (end >> 8) as u8, 0, 0]);
        data[0x68] = 0x80;
        data.extend([1, 2, 3, 4]);
        data
    }

    #[test]
    fn programs_come_out_of_t64_files() {
        assert_eq!(prg_from_t64(&t64(0x0804)).unwrap(), [1, 8, 1, 2, 3]);
        assert_eq!(prg_from_t64(&t64(0xC3C6)).unwrap(), [1, 8, 1, 2, 3, 4]);
        assert_eq!(prg_from_t64(&t64(0x9000)).unwrap(), [1, 8, 1, 2, 3, 4]);
        assert!(prg_from_t64(&t64(0x0804)[..0x80]).is_err());
        assert!(prg_from_t64(b"hello").is_err());
    }
}
