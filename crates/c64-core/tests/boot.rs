//! Boots the whole machine and uses BASIC through the keyboard.

use c64_core::keyboard::joystick;
use c64_core::machine::{C64, Chips};
use std::path::Path;

fn boot(folder: &str) -> C64 {
    boot_with(folder, Chips::C64)
}

fn boot_with(folder: &str, chips: Chips) -> C64 {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(folder);
    let roms = c64_files::load_roms(&folder)
        .unwrap_or_else(|e| panic!("{e}\nRun scripts/fetch-open-roms.ps1 first."));
    let mut c64 = C64::new(roms, None, chips);
    for _ in 0..500 {
        c64.run_frame();
        if c64.screen_text().contains("READY.") {
            // Let the prompt settle and the current picture finish.
            c64.run_frame();
            c64.run_frame();
            return c64;
        }
    }
    panic!("no READY. after 10 seconds:\n{}", c64.screen_text());
}

/// Types a program and RUN, and returns the lines printed after that.
fn output_of(c64: &mut C64, program: &str) -> Vec<String> {
    c64.type_text(program);
    c64.type_text("run\n");
    for _ in 0..50 {
        c64.run_frame();
    }
    let screen = c64.screen_text();
    let mut lines = screen.lines();
    assert!(lines.any(|line| line == "RUN"), "{screen}");
    lines
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// The Open ROMs' BASIC has no numeric expressions, so this only prints strings.
#[test]
fn open_roms_run_a_typed_program() {
    let mut c64 = boot("roms/open");
    let output = output_of(
        &mut c64,
        "10 print \"hello from basic\"\n20 print \"second line\"\n",
    );
    assert_eq!(output, ["HELLO FROM BASIC", "SECOND LINE", "READY."]);
}

/// The KERNAL finds out the television standard by itself, from the number of lines.
#[test]
fn the_kernal_recognises_the_standard() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms");
    if !folder.join("kernal.bin").exists() {
        println!("skipped: no original ROMs");
        return;
    }
    for (chips, expected) in [
        (Chips::C64, 1),
        (Chips::C64.ntsc(), 0),
        (Chips::C64C.ntsc(), 0),
    ] {
        assert_eq!(boot_with("roms", chips).memory.ram[678], expected);
    }
}

/// A machine code program, started with SYS, that copies joystick 2 to the border colour.
#[test]
fn prg_file_reads_the_joystick() {
    let mut c64 = boot("roms/open");
    // C000: SEI; LDA $DC00; AND #$0F; STA $D020; JMP $C001
    let prg = [
        0x00, 0xC0, 0x78, 0xAD, 0x00, 0xDC, 0x29, 0x0F, 0x8D, 0x20, 0xD0, 0x4C, 0x01, 0xC0,
    ];
    c64.start_prg(&prg).unwrap();
    for (switches, color) in [(0, 15), (joystick::UP, 14), (joystick::LEFT, 11)] {
        c64.memory.keyboard.set_joystick(2, switches);
        for _ in 0..10 {
            c64.run_frame();
        }
        assert_eq!(c64.frame()[0], color);
    }
}

#[test]
fn prg_file_with_a_basic_program_runs() {
    let mut c64 = boot("roms/open");
    // 10 PRINT "HI"
    let prg = [
        0x01, 0x08, 0x0B, 0x08, 0x0A, 0x00, 0x99, 0x22, 0x48, 0x49, 0x22, 0x00, 0x00, 0x00,
    ];
    c64.start_prg(&prg).unwrap();
    for _ in 0..50 {
        c64.run_frame();
    }
    let text = c64.screen_text();
    assert!(text.lines().any(|line| line == "HI"), "{text}");
}

/// Compares the boot picture with one that was checked by eye. To approve a new picture, set
/// the environment variable APPROVE=1.
#[test]
fn open_roms_boot_picture() {
    let c64 = boot("roms/open");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/open-roms-boot.png");
    if std::env::var_os("APPROVE").is_some() {
        c64_files::save_png(&path, c64.frame()).unwrap();
    }
    let file = std::io::BufReader::new(std::fs::File::open(&path).unwrap());
    let mut reader = png::Decoder::new(file).read_info().unwrap();
    let mut expected = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut expected).unwrap();
    let different = c64
        .frame()
        .iter()
        .zip(&expected)
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        (c64.frame().len(), different),
        (expected.len(), 0),
        "pixels differ"
    );
}

/// Needs the original ROMs in `roms/`. Without them it only prints a note.
#[test]
fn original_roms_calculate() {
    if !Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../roms/kernal.bin")
        .exists()
    {
        println!("skipped: no original ROMs");
        return;
    }
    let mut c64 = boot("roms");
    assert!(c64.screen_text().contains("38911 BASIC BYTES FREE"));
    // Every pixel around the display belongs to the border.
    for (i, &color) in c64.frame().iter().enumerate() {
        let (x, y) = (i % 384, i / 384);
        if !(32..352).contains(&x) || !(35..235).contains(&y) {
            assert_eq!(color, 14, "border at {x},{y}");
        }
    }
    let output = output_of(&mut c64, "10 for i=1 to 3\n20 print i*i;sqr(i)\n30 next\n");
    assert_eq!(
        output,
        [" 1  1", " 4  1.41421356", " 9  1.73205081", "READY."]
    );
}
