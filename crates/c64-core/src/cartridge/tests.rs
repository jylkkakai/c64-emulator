use super::*;

/// Builds a `.crt` file from chips of (bank, address, contents).
pub(crate) fn crt(kind: u16, exrom: bool, game: bool, chips: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
    let mut data = b"C64 CARTRIDGE   ".to_vec();
    data.extend(0x40u32.to_be_bytes());
    data.extend([1, 0]);
    data.extend(kind.to_be_bytes());
    data.extend([exrom as u8, game as u8]);
    data.resize(0x20, 0);
    data.extend(b"TEST");
    data.resize(0x40, 0);
    for (bank, address, content) in chips {
        data.extend(b"CHIP");
        data.extend((content.len() as u32 + 0x10).to_be_bytes());
        for field in [0, *bank, *address, content.len() as u16] {
            data.extend(field.to_be_bytes());
        }
        data.extend(content);
    }
    data
}

/// A cartridge with 8 KiB banks at $8000 that are filled with their number.
fn banked(kind: u16, banks: u16) -> Cartridge {
    let chips: Vec<_> = (0..banks)
        .map(|bank| (bank, 0x8000, vec![bank as u8; BANK]))
        .collect();
    Cartridge::from_crt(&crt(kind, false, true, &chips)).unwrap()
}

#[test]
fn bad_files_are_refused() {
    let good = crt(0, false, true, &[(0, 0x8000, vec![1; BANK])]);
    assert_eq!(Cartridge::from_crt(&good).unwrap().name(), "TEST");
    assert!(Cartridge::from_crt(b"hello").is_err());
    assert!(Cartridge::from_crt(&good[..0x40]).is_err());
    assert!(Cartridge::from_crt(&good[..0x1000]).is_err());
    let unknown = crt(60, false, true, &[(0, 0x8000, vec![1; BANK])]);
    let error = Cartridge::from_crt(&unknown).err().unwrap();
    assert!(error.contains("type 60"), "{error}");
}

#[test]
fn small_chips_repeat() {
    let mut rom = vec![1; 0x800];
    rom[0] = 9;
    let mut cartridge = Cartridge::from_crt(&crt(0, true, false, &[(0, 0xF000, rom)])).unwrap();
    assert_eq!(cartridge.read_high(0x1000), Some(9));
    assert_eq!(cartridge.read_high(0x1800), Some(9));
    assert_eq!(cartridge.read_high(0x1801), Some(1));
}

#[test]
fn games_switch_banks() {
    let mut ocean = banked(5, 16);
    ocean.write_io(IoPage::One, 0, 0x85);
    assert_eq!((ocean.read_low(0), ocean.read_high(0)), (Some(5), Some(5)));

    let mut magic_desk = banked(19, 8);
    magic_desk.write_io(IoPage::One, 0, 3);
    assert_eq!(magic_desk.read_low(0), Some(3));
    assert_eq!(magic_desk.lines(), (false, true));
    magic_desk.write_io(IoPage::One, 0, 0x80);
    assert_eq!(magic_desk.lines(), (true, true));

    let mut system3 = banked(15, 64);
    system3.write_io(IoPage::One, 40, 0);
    assert_eq!(system3.read_low(0), Some(40));

    let mut dinamic = banked(17, 16);
    dinamic.write_io(IoPage::One, 7, 0);
    assert_eq!(dinamic.read_low(0), Some(0));
    dinamic.read_io(IoPage::One, 7);
    assert_eq!(dinamic.read_low(0), Some(7));
    dinamic.reset();
    assert_eq!(dinamic.read_low(0), Some(0));
}

#[test]
fn fun_play_scatters_its_bank_bits() {
    let chips = [0x00, 0x38, 0x01, 0x39].map(|value| (value, 0x8000, vec![value as u8; BANK]));
    let mut cartridge = Cartridge::from_crt(&crt(7, false, true, &chips)).unwrap();
    for value in [0x00, 0x38, 0x01, 0x39] {
        cartridge.write_io(IoPage::One, 0, value);
        assert_eq!(cartridge.read_low(0), Some(value));
    }
    cartridge.write_io(IoPage::One, 0, 0x86);
    assert_eq!(cartridge.lines(), (true, true));
}

#[test]
fn zaxxon_switches_by_reading() {
    let chips = [
        (0, 0x8000, vec![7; 0x1000]),
        (0, 0xA000, vec![1; BANK]),
        (1, 0xA000, vec![2; BANK]),
    ];
    let mut cartridge = Cartridge::from_crt(&crt(18, false, false, &chips)).unwrap();
    assert_eq!(cartridge.read_low(0x1000), Some(7));
    assert_eq!(cartridge.read_high(0), Some(2));
    assert_eq!(cartridge.read_low(0), Some(7));
    assert_eq!(cartridge.read_high(0), Some(1));
}

#[test]
fn epyx_fastload_turns_itself_off() {
    let mut cartridge = banked(10, 1);
    for _ in 0..500 {
        cartridge.tick();
    }
    assert_eq!(cartridge.lines(), (false, true));
    cartridge.read_low(0);
    for _ in 0..511 {
        cartridge.tick();
    }
    assert_eq!(cartridge.lines(), (false, true));
    cartridge.tick();
    assert_eq!(cartridge.lines(), (true, true));
    cartridge.read_io(IoPage::One, 0);
    assert_eq!(cartridge.lines(), (false, true));
}

#[test]
fn freezing_waits_for_the_interrupt() {
    let mut cartridge = banked(1, 4);
    cartridge.write_io(IoPage::One, 0, 0x04);
    assert_eq!(cartridge.lines(), (true, true));
    cartridge.interrupt_started();
    assert_eq!(cartridge.lines(), (true, true));

    cartridge.freeze();
    assert!(cartridge.nmi());
    assert_eq!(cartridge.lines(), (true, true));
    cartridge.interrupt_started();
    assert_eq!(cartridge.lines(), (true, false));
    // The freezer may switch banks, but keeps control until it lets go.
    cartridge.write_io(IoPage::One, 0, 0x10);
    assert_eq!(cartridge.lines(), (true, false));
    assert_eq!(cartridge.read_high(0), Some(2));
    cartridge.write_io(IoPage::One, 0, 0x40);
    assert!(!cartridge.nmi());
    assert_eq!(cartridge.lines(), (false, true));
}

#[test]
fn flash_can_be_erased_programmed_and_saved() {
    let chips = [(0, 0x8000, vec![0; BANK]), (9, 0xA000, vec![0x55; BANK])];
    let mut cartridge = Cartridge::from_crt(&crt(32, true, false, &chips)).unwrap();
    let unlock = |c: &mut Cartridge, command| {
        c.write_low(0x555, 0xAA);
        c.write_low(0x2AA, 0x55);
        c.write_low(0x555, command);
    };
    unlock(&mut cartridge, 0x90);
    assert_eq!(
        (cartridge.read_low(0), cartridge.read_low(1)),
        (Some(1), Some(0xA4))
    );
    cartridge.write_low(0, 0xF0);
    assert_eq!(cartridge.read_low(0), Some(0));
    assert!(!cartridge.changed());

    unlock(&mut cartridge, 0x80);
    cartridge.write_low(0x555, 0xAA);
    cartridge.write_low(0x2AA, 0x55);
    cartridge.write_low(0, 0x30);
    assert_eq!(cartridge.read_low(0), Some(0xFF));
    unlock(&mut cartridge, 0xA0);
    cartridge.write_low(0x10, 0x42);
    assert_eq!(cartridge.read_low(0x10), Some(0x42));
    assert!(cartridge.changed());

    let mut again = Cartridge::from_crt(&cartridge.to_crt().unwrap()).unwrap();
    assert_eq!(again.name(), "TEST");
    assert_eq!(
        (again.read_low(0x10), again.read_low(0x11)),
        (Some(0x42), Some(0xFF))
    );
    again.write_io(IoPage::One, 0, 9);
    assert_eq!(again.read_high(0), Some(0x55));

    // Outside Ultimax mode the chips don't see any writes.
    cartridge.write_io(IoPage::One, 2, 7);
    unlock(&mut cartridge, 0x90);
    assert_eq!(cartridge.read_low(1), Some(0xFF));
}
