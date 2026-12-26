//! Saves programs on a tape with the original KERNAL, and loads them again.

use c64_core::machine::{C64, Chips};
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

/// Types a program, and saves it at the place where the tape is.
fn save(c64: &mut C64, name: &str) {
    c64.type_text(&format!("new\n10 print \"from {name}\"\nsave \"{name}\"\n"));
    run_until(c64, "PRESS RECORD", 50);
    c64.memory.datasette.start_recording().unwrap();
    // The motor also stops between the header and the program.
    let mut stopped = 0;
    for _ in 0..60 * 50 {
        c64.run_frame();
        stopped = if c64.memory.tape_motor() {
            0
        } else {
            stopped + 1
        };
        if stopped == 50 {
            c64.memory.datasette.set_playing(false);
            // Clear the screen for the next one.
            c64.type_text("sys 58692\n");
            return;
        }
    }
    panic!("{}", c64.screen_text());
}

#[test]
fn saved_programs_load_again() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms");
    if !folder.join("kernal.bin").exists() {
        println!("skipped: no original ROMs");
        return;
    }
    let roms = c64_files::load_roms(&folder).unwrap();
    let mut c64 = C64::new(roms.clone(), None, Chips::C64);
    c64.memory.datasette.insert(Some(Tape::blank(false)));
    run_until(&mut c64, "READY.", 500);
    save(&mut c64, "one");
    save(&mut c64, "two");
    // Replace the first one, without damaging the second.
    c64.memory.datasette.rewind();
    save(&mut c64, "new");
    let image = c64.memory.datasette.tape().unwrap().to_image();

    let mut c64 = C64::new(roms, None, Chips::C64);
    c64.start_tape(Tape::from_image(&image).unwrap()).unwrap();
    run_until(&mut c64, "FOUND NEW", 1500);
    run_until(&mut c64, "\nFROM NEW", 2500);
    // The program has stopped the motor.
    assert!(!c64.memory.tape_motor());
    c64.type_text("sys 58692\nload\n");
    run_until(&mut c64, "FOUND TWO", 2500);
    run_until(&mut c64, "LOADING\nREADY.", 2500);
    c64.type_text("run\n");
    run_until(&mut c64, "\nFROM TWO", 50);
}
