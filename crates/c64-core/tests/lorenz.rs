//! Wolfgang Lorenz's C64 Emulator Test Suite.
//!
//! The programs print through the KERNAL and chain-load each other. Here each one runs on its
//! own, on a small stand-in KERNAL with only the routines they use, so no copyrighted ROMs
//! are needed.

use c64_core::cia::CiaModel;
use c64_core::cpu::{FLAG_U, Registers};
use c64_core::machine::{C64, Chips};
use c64_core::memory::{Area, Roms};
use std::sync::atomic::{AtomicUsize, Ordering};

const CHROUT: u16 = 0xFFD2;
const LOAD: u16 = 0xFFD5;
const GETIN: u16 = 0xFFE4;
/// Where the KERNAL's own BRK handler lives.
const WARM_START: u16 = 0xFE66;
/// SYS 2062, from the BASIC line in front of every program.
const ENTRY: u16 = 0x080E;

/// Not tests, or needing the original ROMs.
const SKIPPED: [(&str, &str); 6] = [
    ("template", "an empty example"),
    ("finish", "only prints a message"),
    ("nextdisk1", "only prints a message"),
    ("nextdisk2", "only prints a message"),
    ("nextdisk3", "only prints a message"),
    ("mmufetch", "runs code out of the original BASIC and KERNAL"),
];

fn stand_in_roms() -> Roms {
    let mut kernal = Box::new([0u8; 0x2000]);
    let mut put = |addr: u16, code: &[u8]| {
        let start = (addr - 0xE000) as usize;
        kernal[start..start + code.len()].copy_from_slice(code);
    };
    // Reset: set up the hardware and vectors, then idle.
    #[rustfmt::skip]
    put(0xE400, &[
        0x78, 0xD8, 0xA2, 0xFF, 0x9A, // SEI, CLD, LDX #$FF, TXS
        0x20, 0xA3, 0xFD,             // JSR IOINIT
        0x20, 0x8A, 0xFF,             // JSR RESTOR
        0x58, 0x4C, 0x0C, 0xE4,       // CLI, JMP *
    ]);
    // Default IRQ handler: acknowledge CIA 1 and return.
    put(
        0xEA31,
        &[0xAD, 0x0D, 0xDC, 0x68, 0xA8, 0x68, 0xAA, 0x68, 0x40],
    );
    // IOINIT: a table of (value, address) stores.
    let mut ioinit = Vec::new();
    for (value, addr) in [
        (0x7F, 0xDC0D),
        (0x7F, 0xDD0D),
        (0x7F, 0xDC00),
        (0x08, 0xDC0E),
        (0x08, 0xDD0E),
        (0x08, 0xDC0F),
        (0x08, 0xDD0F),
        (0x00, 0xDC03),
        (0x00, 0xDD03),
        (0xFF, 0xDC02),
        (0x07, 0xDD00),
        (0x3F, 0xDD02),
        (0x37, 0x0001),
        (0x2F, 0x0000),
        (0x25, 0xDC04),
        (0x40, 0xDC05),
        (0x81, 0xDC0D),
        (0x11, 0xDC0E),
    ] as [(u8, u16); 18]
    {
        ioinit.extend([0xA9, value, 0x8D, addr as u8, (addr >> 8) as u8]);
    }
    ioinit.push(0x60);
    assert!(ioinit.len() <= 0xA0);
    put(0xFDA3, &ioinit);
    // RESTOR: the IRQ, BRK and NMI vectors.
    let mut restor = Vec::new();
    for (vector, handler) in [
        (0x0314u16, 0xEA31u16),
        (0x0316, WARM_START),
        (0x0318, 0xFE47),
    ] {
        for (addr, value) in [(vector, handler as u8), (vector + 1, (handler >> 8) as u8)] {
            restor.extend([0xA9, value, 0x8D, addr as u8, (addr >> 8) as u8]);
        }
    }
    restor.push(0x60);
    put(0xE500, &restor);
    // NMI entry (SEI, JMP ($0318)) and default handler (RTI).
    put(0xFE43, &[0x78, 0x6C, 0x18, 0x03, 0x40]);
    // IRQ entry: save registers, then go through the BRK or IRQ vector.
    #[rustfmt::skip]
    put(0xFF48, &[
        0x48, 0x8A, 0x48, 0x98, 0x48, 0xBA, // PHA, TXA, PHA, TYA, PHA, TSX
        0xBD, 0x04, 0x01, 0x29, 0x10,       // LDA $0104,X, AND #$10
        0xF0, 0x03,                         // BEQ +3
        0x6C, 0x16, 0x03,                   // JMP ($0316)
        0x6C, 0x14, 0x03,                   // JMP ($0314)
    ]);
    put(0xFF84, &[0x4C, 0xA3, 0xFD]);
    put(0xFF8A, &[0x4C, 0x00, 0xE5]);
    for addr in [0xFFBA, 0xFFBD, CHROUT, LOAD, GETIN] {
        put(addr, &[0x60]);
    }
    put(0xFFFA, &[0x43, 0xFE, 0x00, 0xE4, 0x48, 0xFF]);

    // The "mmu" test identifies each ROM by its first byte.
    let mut basic = Box::new([0u8; 0x2000]);
    let mut character = Box::new([0u8; 0x1000]);
    (basic[0], kernal[0], character[0]) = (0x94, 0x85, 0x3C);
    Roms {
        basic,
        kernal,
        character,
    }
}

/// Runs one program and returns what it printed if it failed.
fn run(name: &str, model: CiaModel, roms: Roms) -> Result<(), String> {
    let path = format!(
        "{}/../../test-data/lorenz/{name}.prg",
        env!("CARGO_MANIFEST_DIR")
    );
    let prg = std::fs::read(&path)
        .map_err(|e| format!("{path}: {e}\nRun scripts/fetch-test-data.ps1 first."))?;

    let chips = Chips {
        cia: model,
        ..Chips::C64
    };
    let mut c64 = C64::new(roms, None, chips);
    // The original KERNAL tests all of the memory first, which takes over two seconds.
    for _ in 0..4_000_000 {
        c64.tick();
    }
    while !c64.cpu.at_instruction_start() {
        c64.tick();
    }
    let start = u16::from_le_bytes([prg[0], prg[1]]) as usize;
    c64.memory.ram[start..start + prg.len() - 2].copy_from_slice(&prg[2..]);
    c64.cpu.set_registers(Registers {
        pc: ENTRY,
        a: 0,
        x: 0,
        y: 0,
        sp: 0xF6,
        p: FLAG_U,
    });

    let mut output = String::new();
    let mut failure = "timed out";
    let limit = c64.cycle() + 1_000_000_000;
    while c64.cycle() < limit {
        let regs = c64.cpu.registers();
        // Some programs run test code in the RAM under these entry points.
        if c64.cpu.at_instruction_start() && c64.memory.area(regs.pc) == Area::Kernal {
            match regs.pc {
                CHROUT => match regs.a {
                    13 => output.push('\n'),
                    c @ 0x20..=0x5F => output.push(c as char),
                    _ => {}
                },
                LOAD if output.contains(" - OK") => return Ok(()),
                // The programs wait for a key after reporting an error.
                GETIN => {
                    failure = "reported an error";
                    break;
                }
                WARM_START => {
                    failure = "crashed into BRK";
                    break;
                }
                _ => {}
            }
        }
        if c64.cpu.is_jammed() {
            failure = "jammed";
            break;
        }
        c64.tick();
    }
    Err(format!(
        "{failure} at {:04X?}\n{output}",
        c64.cpu.registers()
    ))
}

#[test]
fn all_programs() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-data/lorenz");
    let mut programs: Vec<(String, CiaModel)> = Vec::new();
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap_or_else(|e| panic!("{folder}: {e}\nRun scripts/fetch-test-data.ps1 first."))
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".prg").map(str::to_string)
        })
        .filter(|name| !SKIPPED.iter().any(|(skipped, _)| skipped == name))
        .collect();
    names.sort();
    for name in &names {
        // Tests that depend on the CIA revision come in pairs; the rest must pass on both.
        let has_new = names.contains(&format!("{name}new"));
        if !name.ends_with("new") {
            programs.push((name.clone(), CiaModel::Mos6526));
        }
        if !has_new && (name.ends_with("new") || name.contains("cia") || is_cia_test(name)) {
            programs.push((name.clone(), CiaModel::Mos6526A));
        }
    }
    assert!(
        programs.len() > 270,
        "only {} programs found",
        programs.len()
    );

    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut failures: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut failures = Vec::new();
                    while let Some((name, model)) =
                        programs.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        if let Err(message) = run(name, *model, stand_in_roms()) {
                            failures.push(format!("== {name} on {model:?}: {message}"));
                        }
                    }
                    failures
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap())
            .collect()
    });
    failures.sort();
    println!("{} runs, {} failed", programs.len(), failures.len());
    assert!(
        failures.is_empty(),
        "{} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn is_cia_test(name: &str) -> bool {
    ["loadth", "cnto2", "flipos", "oneshot", "cntdef"].contains(&name)
}

/// Needs the original ROMs in `roms/`. Without them it only prints a note.
#[test]
fn programs_that_use_the_original_roms() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms");
    if !folder.join("kernal.bin").exists() {
        println!("skipped: no original ROMs in {}", folder.display());
        return;
    }
    let roms = c64_files::load_roms(&folder).unwrap();
    for name in ["mmufetch", "mmu", "irq", "nmi"] {
        if let Err(message) = run(name, CiaModel::Mos6526, roms.clone()) {
            panic!("{name}: {message}");
        }
    }
}
