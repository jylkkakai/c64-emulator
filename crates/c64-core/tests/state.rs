//! Saved states, with the open-source ROMs.

use c64_core::cartridge::Cartridge;
use c64_core::drive::{Disk, ROM_SIZE};
use c64_core::machine::{C64, Chips};
use c64_core::memory::Roms;
use std::path::Path;

fn open_roms() -> Roms {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms/open");
    c64_files::load_roms(&folder)
        .unwrap_or_else(|e| panic!("{e}\nRun scripts/fetch-open-roms.ps1 first."))
}

/// A machine with a drive whose program only counts, and an EasyFlash that starts turned off.
fn machine() -> C64 {
    let roms = open_roms();
    let mut file = b"C64 CARTRIDGE   \0\0\0\x40\x01\0\0\x20\x01\0".to_vec();
    file.resize(0x40, 0);
    file.extend(b"CHIP\0\0\x20\x10\0\0\0\0\xA0\0\x20\0");
    let mut rom = vec![0xFF; 0x2000];
    // LDA #4 (cartridge off), STA $DE02, and the reset vector. $FCE2 is the KERNAL's own start.
    rom[0x1CDD..0x1CE2].copy_from_slice(&[0xA9, 4, 0x8D, 2, 0xDE]);
    rom[0x1FFC..0x1FFE].copy_from_slice(&[0xDD, 0xFC]);
    file.extend(rom);
    let cartridge = Cartridge::from_crt(&file).unwrap();

    let mut c64 = C64::new(roms, Some(cartridge), Chips::C64);
    // INC $10, JMP $C000.
    let mut drive_rom = Box::new([0; ROM_SIZE]);
    drive_rom[..5].copy_from_slice(&[0xE6, 0x10, 0x4C, 0, 0xC0]);
    drive_rom[0x3FFC..].copy_from_slice(&[0, 0xC0, 0, 0xC0]);
    c64.connect_drive(drive_rom);
    c64
}

fn run(c64: &mut C64, frames: usize) {
    (0..frames).for_each(|_| c64.run_frame());
}

#[test]
fn a_loaded_state_continues_exactly() {
    let mut c64 = machine();
    c64.memory.sid.set_sample_rate(44_100.0);
    run(&mut c64, 200);
    assert!(
        c64.screen_text().contains("READY."),
        "{}",
        c64.screen_text()
    );
    c64.type_text("10 print \"hello\": goto 10\nrun\n");
    // Stop in the middle of a frame.
    (0..12_345).for_each(|_| c64.tick());
    let saved = c64.save_state("a note");
    run(&mut c64, 50);
    let expected = c64.save_state("");

    let mut other = machine();
    run(&mut other, 3);
    assert_eq!(other.load_state(&saved).unwrap(), "a note");
    assert!(other.save_state("a note") == saved);
    run(&mut other, 50);
    assert!(other.save_state("") == expected);
    assert!(other.frame() == c64.frame());

    // Back in time on the same machine, which keeps its sound output.
    c64.load_state(&saved).unwrap();
    c64.memory.sid.take_samples();
    run(&mut c64, 50);
    assert!(c64.save_state("") == expected);
    assert!(!c64.memory.sid.take_samples().is_empty());
}

#[test]
fn the_disk_stays_in_the_drive() {
    let mut c64 = machine();
    let saved = c64.save_state("");
    let disk = Disk::from_image(&vec![0; 174_848]).unwrap();
    c64.memory.drive.as_mut().unwrap().insert(Some(disk));
    c64.load_state(&saved).unwrap();
    assert!(c64.memory.drive.as_mut().unwrap().disk().is_some());
    run(&mut c64, 2);
}

#[test]
fn wrong_states_are_refused() {
    let mut c64 = machine();
    let saved = c64.save_state("");
    let mut refused = |data: &[u8], reason: &str| {
        let error = c64.load_state(data).unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert!(c64.save_state("") == saved);
    };
    refused(b"hello", "not a saved state");
    refused(&saved[..12], "damaged");
    refused(&saved[..saved.len() - 1], "damaged");
    let mut damaged = saved.clone();
    damaged[1000] ^= 1;
    refused(&damaged, "damaged");

    c64.memory.cartridge = None;
    let error = c64.load_state(&saved).unwrap_err();
    assert!(error.contains("another cartridge"), "{error}");
}

/// Old states would be misread if the layout changed without a new version number.
#[test]
fn the_layout_has_not_changed() {
    assert_eq!(
        machine().save_state("").len(),
        278_537,
        "If the state of the machine changed, increase VERSION in state.rs, then update this size."
    );
}

/// A saved state brings its own chips, whichever machine loads it.
#[test]
fn a_state_keeps_its_chips() {
    let roms = open_roms();
    let state = C64::new(roms.clone(), None, Chips::C64C).save_state("");
    let mut other = C64::new(roms, None, Chips::C64);
    other.load_state(&state).unwrap();
    assert!(other.save_state("") == state);
}
