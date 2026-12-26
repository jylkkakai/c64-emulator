//! The freeze button, with small made-up ROMs instead of a real cartridge's.

use c64_core::cartridge::Cartridge;
use c64_core::cia::CiaModel;
use c64_core::machine::C64;
use c64_core::memory::Roms;

const COUNTER: usize = 0x0400;
const MARK: usize = 0x0500;

fn action_replay() -> Cartridge {
    let mut rom = vec![0; 0x2000];
    // The interrupt handler: LDA #1, STA $0500, LDA #$44 (let go and turn off), STA $DE00.
    rom[0x100..0x10A].copy_from_slice(&[0xA9, 1, 0x8D, 0, 5, 0xA9, 0x44, 0x8D, 0, 0xDE]);
    rom[0x1FFA..0x1FFC].copy_from_slice(&[0x00, 0xE1]);

    let mut file = b"C64 CARTRIDGE   \0\0\0\x40\x01\0\0\x01\0\x01".to_vec();
    file.resize(0x40, 0);
    file.extend(b"CHIP\0\0\x20\x10\0\0\0\0\x80\0\x20\0");
    file.extend(rom);
    Cartridge::from_crt(&file).unwrap()
}

#[test]
fn freezing_and_letting_go() {
    let mut kernal = Box::new([0; 0x2000]);
    // LDX #$FF, TXS, LDA #4 (cartridge off), STA $DE00, then INC $0400 and JMP for ever.
    kernal[..14].copy_from_slice(&[
        0xA2, 0xFF, 0x9A, 0xA9, 4, 0x8D, 0, 0xDE, 0xEE, 0, 4, 0x4C, 8, 0xE0,
    ]);
    kernal[0x1FFC..0x1FFE].copy_from_slice(&[0x00, 0xE0]);
    // The handler ends here, after the cartridge has let go: RTI.
    kernal[0x10A] = 0x40;
    let roms = Roms {
        basic: Box::new([0; 0x2000]),
        kernal,
        character: Box::new([0; 0x1000]),
    };
    let mut c64 = C64::new(roms, Some(action_replay()), CiaModel::Mos6526);
    c64.memory.ram[MARK] = 0;
    c64.run_frame();
    for _ in 0..2 {
        assert_eq!(c64.memory.ram[MARK], 0);
        c64.memory.cartridge.as_mut().unwrap().freeze();
        c64.run_frame();
        assert_eq!(
            c64.memory.ram[MARK], 1,
            "the cartridge's handler didn't run"
        );
        // The program carries on afterwards.
        let count = c64.memory.ram[COUNTER];
        (0..20).for_each(|_| c64.tick());
        assert_ne!(c64.memory.ram[COUNTER], count);
        c64.memory.ram[MARK] = 0;
    }
}
