//! Uses the disk drive from BASIC. Needs the original ROMs, including the drive's.

use c64_core::drive::{Disk, blank_d64};
use c64_core::machine::{C64, Chips};
use std::path::Path;

/// A machine with a blank, unformatted disk.
fn start() -> Option<C64> {
    let roms = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms");
    if !roms.join("kernal.bin").exists() || !roms.join("dos1541.bin").exists() {
        println!("skipped: no original ROMs");
        return None;
    }
    let mut c64 = C64::new(c64_files::load_roms(&roms).unwrap(), None, Chips::C64);
    c64.connect_drive(c64_files::load_drive_rom(&roms).unwrap().unwrap());
    let disk = Disk::from_image(&vec![0; 683 * 256]).unwrap();
    c64.memory.drives[0].insert(Some(disk));
    (0..150).for_each(|_| c64.run_frame());
    Some(c64)
}

/// Types a command, waits until BASIC is ready again, and returns the screen.
fn command(c64: &mut C64, text: &str, seconds: usize) -> String {
    c64.type_text(text);
    for _ in 0..seconds * 50 {
        let screen = c64.screen_text();
        if screen.trim_end().ends_with("READY.") {
            return screen;
        }
        c64.run_frame();
    }
    panic!("no answer to {text:?}:\n{}", c64.screen_text());
}

#[test]
fn format_save_and_load() {
    let Some(mut c64) = start() else { return };
    command(&mut c64, "open1,8,15,\"n:test disk,kj\":close1\n", 150);
    // The drive formats disks the same way as we do.
    let formatted = c64.memory.drives[0].disk().unwrap().to_image().unwrap();
    let blank = blank_d64("test disk", *b"KJ");
    assert_eq!(formatted.len(), blank.len());
    let directory = 0x16500..0x16700;
    assert_eq!(formatted[directory.clone()], blank[directory]);
    c64.type_text("10 print\"it works\"\n");
    command(&mut c64, "save\"hello\",8\n", 30);

    // Take the disk out through a .d64 file.
    let disk = c64.memory.drives[0].insert(None).unwrap();
    assert!(disk.changed());
    let image = disk.to_image().unwrap();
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

/// A .g64 file in which nothing was ever written.
fn blank_g64() -> Vec<u8> {
    let mut file = b"GCR-1541\0\x54\xF8\x1E".to_vec();
    file.resize(12 + 84 * 8, 0);
    file
}

#[test]
fn g64_files_can_be_written() {
    let Some(mut c64) = start() else { return };
    let mut image = blank_g64();
    // The second time, the tracks are already in the file.
    for name in ["first", "second"] {
        let disk = Disk::from_image(&image).unwrap();
        c64.memory.drives[0].insert(Some(disk));
        (0..50).for_each(|_| c64.run_frame());
        if name == "first" {
            command(&mut c64, "open1,8,15,\"n:test disk,kj\":close1\n", 150);
        }
        c64.type_text(&format!("new\n10 print\"{name} program\"\n"));
        command(&mut c64, &format!("save\"{name}\",8\n"), 30);
        let size = image.len();
        image = c64.memory.drives[0].disk().unwrap().to_image().unwrap();
        if name == "second" {
            assert_eq!(image.len(), size);
        }
    }

    let mut c64 = start().unwrap();
    c64.memory.drives[0].insert(Some(Disk::from_image(&image).unwrap()));
    (0..50).for_each(|_| c64.run_frame());
    for name in ["first", "second"] {
        command(&mut c64, &format!("load\"{name}\",8\n"), 30);
        let screen = command(&mut c64, "run\n", 5);
        let expected = format!("\n{} PROGRAM", name.to_uppercase());
        assert!(screen.contains(&expected), "{screen}");
    }
}

#[test]
fn two_drives_work_side_by_side() {
    let Some(mut c64) = start() else { return };
    let roms = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms");
    c64.connect_drive(c64_files::load_drive_rom(&roms).unwrap().unwrap());
    let blank = Disk::from_image(&vec![0; 683 * 256]).unwrap();
    c64.memory.drives[1].insert(Some(blank));
    (0..150).for_each(|_| c64.run_frame());
    for device in [8, 9] {
        let format = format!("open1,{device},15,\"n:disk {device},kj\":close1\n");
        command(&mut c64, &format, 150);
        c64.type_text(&format!("new\n10 print\"from drive {device}\"\n"));
        command(&mut c64, &format!("save\"hello\",{device}\n"), 30);
    }
    for device in [8, 9] {
        command(&mut c64, &format!("load\"hello\",{device}\n"), 30);
        let screen = command(&mut c64, "run\n", 5);
        let expected = format!("\nFROM DRIVE {device}");
        assert!(screen.contains(&expected), "{screen}");
        let image = c64.memory.drives[device - 8].disk().unwrap().to_image();
        assert_eq!(image.unwrap()[0x16595], b'0' + device as u8);
    }
    // Copy a file from one to the other, with both open at once.
    c64.type_text("new\n10 open1,8,2,\"text,s,w\":print#1,\"moved\":close1\n");
    c64.type_text("20 open1,8,2,\"text\":open2,9,2,\"copy,s,w\"\n");
    c64.type_text("30 input#1,a$:print#2,a$:close1:close2\n");
    c64.type_text("40 open2,9,2,\"copy\":input#2,b$:close2:print b$;len(b$)\n");
    let screen = command(&mut c64, "run\n", 60);
    assert!(screen.contains("\nMOVED 5"), "{screen}");
}
