//! Klaus Dormann's 6502 functional test.

use c64_core::bus::FlatRam;
use c64_core::cpu::{Cpu, FLAG_I, Pins, Registers};

/// Where the prebuilt binary loops forever once every test has passed (see its .lst file).
const SUCCESS: u16 = 0x3469;

#[test]
fn functional_test() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../test-data/dormann/bin_files/6502_functional_test.bin"
    );
    let image = std::fs::read(path)
        .unwrap_or_else(|e| panic!("{path}: {e}\nRun scripts/fetch-test-data.ps1 first."));
    let mut ram = FlatRam::new();
    ram.0.copy_from_slice(&image);

    let mut cpu = Cpu::new();
    cpu.set_registers(Registers {
        pc: 0x0400,
        a: 0,
        x: 0,
        y: 0,
        sp: 0xFF,
        p: FLAG_I,
    });

    let mut previous_pc = None;
    for _ in 0..200_000_000u64 {
        if cpu.at_instruction_start() {
            let pc = cpu.registers().pc;
            if previous_pc == Some(pc) {
                assert_eq!(
                    pc, SUCCESS,
                    "trapped at {pc:04X}; look it up in the .lst file"
                );
                return;
            }
            previous_pc = Some(pc);
        }
        cpu.tick(&mut ram, Pins::default());
    }
    panic!("no result after 200 million cycles");
}
