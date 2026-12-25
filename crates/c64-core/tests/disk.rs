//! Uses the disk drive from BASIC. Needs the original ROMs, including the drive's.

use c64_core::cia::CiaModel;
use c64_core::drive::Disk;
use c64_core::machine::C64;
use std::path::Path;

/// A machine with a blank, unformatted disk.
fn start() -> Option<C64> {
    let roms = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms");
    if !roms.join("kernal.bin").exists() || !roms.join("dos1541.bin").exists() {
        println!("skipped: no original ROMs");
        return None;
    }
    let mut c64 = C64::new(
        c64_files::load_roms(&roms).unwrap(),
        None,
        CiaModel::Mos6526,
    );
    c64.connect_drive(c64_files::load_drive_rom(&roms).unwrap().unwrap());
    let disk = Disk::from_image(&vec![0; 683 * 256]).unwrap();
    c64.memory.drive.as_mut().unwrap().insert(Some(disk));
    (0..150).for_each(|_| c64.run_frame());
    Some(c64)
}

/// Types a command and waits for the next READY.
fn command(c64: &mut C64, text: &str, seconds: usize) -> String {
    let ready = |c64: &C64| c64.screen_text().matches("READY.").count();
    let before = ready(c64);
    c64.type_text(text);
    for _ in 0..seconds * 50 {
        if ready(c64) > before {
            return c64.screen_text();
        }
        c64.run_frame();
    }
    panic!("no answer to {text:?}:\n{}", c64.screen_text());
}

#[test]
fn format_save_and_load() {
    let Some(mut c64) = start() else { return };
    command(&mut c64, "open1,8,15,\"n:test disk,kj\":close1\n", 150);
    c64.type_text("10 print\"it works\"\n");
    command(&mut c64, "save\"hello\",8\n", 30);

    // Take the disk out through a .d64 file.
    let disk = c64.memory.drive.as_mut().unwrap().insert(None).unwrap();
    assert!(disk.changed());
    let image = disk.to_d64().unwrap();
    assert_eq!(&image[0x16590..0x16599], b"TEST DISK");

    let mut c64 = start().unwrap();
    let disk = Disk::from_image(&image).unwrap();
    c64.start_disk(disk).unwrap();
    for _ in 0..500 {
        c64.run_frame();
    }
    assert!(
        c64.screen_text().contains("\nIT WORKS"),
        "{}",
        c64.screen_text()
    );
}
