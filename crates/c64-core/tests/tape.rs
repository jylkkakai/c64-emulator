//! Saves a program with the original KERNAL, records the tape signal, and loads it again.

use c64_core::cia::CiaModel;
use c64_core::machine::C64;
use c64_core::tape::Tape;
use std::path::Path;

fn run_until(c64: &mut C64, text: &str, frames: usize) {
    for _ in 0..frames {
        if c64.screen_text().contains(text) {
            return;
        }
        c64.run_frame();
    }
    panic!("no '{text}':\n{}", c64.screen_text());
}

#[test]
fn a_saved_program_loads_again() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms");
    if !folder.join("kernal.bin").exists() {
        println!("skipped: no original ROMs");
        return;
    }
    let roms = c64_files::load_roms(&folder).unwrap();
    let mut c64 = C64::new(roms.clone(), None, CiaModel::Mos6526);
    run_until(&mut c64, "READY.", 500);
    c64.type_text("10 print \"from tape\"\nsave \"hello\"\n");
    run_until(&mut c64, "PRESS RECORD", 50);
    c64.memory.datasette.set_playing(true);

    let mut image = b"C64-TAPE-RAW\x01\0\0\0\0\0\0\0".to_vec();
    let (mut level, mut last) = (c64.memory.tape_output(), c64.cycle());
    let limit = last + 60 * 985_248;
    // The motor also stops between the header and the program.
    let mut stopped = 0;
    while stopped < 985_248 {
        stopped = if c64.memory.tape_motor() {
            0
        } else {
            stopped + 1
        };
        assert!(c64.cycle() < limit, "{}", c64.screen_text());
        c64.tick();
        let new = c64.memory.tape_output();
        // The signal comes back inverted, so this is a falling edge when it is played.
        if !level && new {
            let length = (c64.cycle() - last) as u32;
            last = c64.cycle();
            image.push(0);
            image.extend(&length.to_le_bytes()[..3]);
        }
        level = new;
    }

    let mut c64 = C64::new(roms, None, CiaModel::Mos6526);
    c64.start_tape(Tape::from_image(&image).unwrap()).unwrap();
    run_until(&mut c64, "FOUND HELLO", 1500);
    run_until(&mut c64, "\nFROM TAPE", 2500);
    // The program has stopped the motor.
    assert!(!c64.memory.tape_motor());
}
