//! An Am29F040 flash memory chip: 512 KiB in 8 sectors. Programming and erasing take no time.

use super::{BANK, Bank};

pub(super) const BANKS: usize = 64;
const SECTOR: usize = 0x10000;
/// What the chip answers when asked for its maker and type.
const MAKER: u8 = 0x01;
const TYPE: u8 = 0xA4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Read,
    Identify,
    /// The first and second write that open a command.
    Unlocked1,
    Unlocked2,
    Program,
    /// An erase command needs to be opened twice.
    Erase,
    EraseUnlocked1,
    EraseUnlocked2,
}

#[derive(Clone)]
pub(super) struct Flash {
    data: Vec<u8>,
    state: State,
    pub changed: bool,
}

impl Flash {
    pub(super) fn new(banks: &[Bank]) -> Self {
        let mut data: Vec<u8> = banks.iter().flat_map(|bank| bank.iter().copied()).collect();
        data.resize(BANKS * BANK, 0xFF);
        Flash {
            data,
            state: State::Read,
            changed: false,
        }
    }

    pub(super) fn reset(&mut self) {
        self.state = State::Read;
    }

    pub(super) fn bank(&self, bank: usize) -> &[u8; BANK] {
        self.data[bank * BANK..][..BANK].try_into().unwrap()
    }

    pub(super) fn read(&self, bank: usize, offset: usize) -> u8 {
        if self.state != State::Identify {
            return self.data[bank * BANK + offset];
        }
        match offset & 0xFF {
            0 => MAKER,
            1 => TYPE,
            // No sector is protected.
            _ => 0,
        }
    }

    pub(super) fn write(&mut self, bank: usize, offset: usize, value: u8) {
        let address = bank * BANK + offset;
        self.state = match (self.state, address & 0x7FF, value) {
            (State::Program, _, _) => {
                // Programming can only clear bits.
                self.data[address] &= value;
                self.changed = true;
                State::Read
            }
            (_, _, 0xF0) => State::Read,
            (State::Read | State::Identify, 0x555, 0xAA) => State::Unlocked1,
            (State::Unlocked1, 0x2AA, 0x55) => State::Unlocked2,
            (State::Unlocked2, 0x555, 0x90) => State::Identify,
            (State::Unlocked2, 0x555, 0xA0) => State::Program,
            (State::Unlocked2, 0x555, 0x80) => State::Erase,
            (State::Erase, 0x555, 0xAA) => State::EraseUnlocked1,
            (State::EraseUnlocked1, 0x2AA, 0x55) => State::EraseUnlocked2,
            (State::EraseUnlocked2, _, 0x30) => {
                self.erase(address / SECTOR * SECTOR, SECTOR);
                State::Read
            }
            (State::EraseUnlocked2, 0x555, 0x10) => {
                self.erase(0, self.data.len());
                State::Read
            }
            _ => State::Read,
        };
    }

    fn erase(&mut self, start: usize, length: usize) {
        self.data[start..start + length].fill(0xFF);
        self.changed = true;
    }
}
