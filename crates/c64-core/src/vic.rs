//! Placeholder for the VIC-II: register storage and a raster counter, enough for programs that
//! wait for the border. The real chip arrives in phase 3.

use crate::machine::{CYCLES_PER_LINE, LINES};

#[derive(Clone, Debug)]
pub(crate) struct Vic {
    registers: [u8; 0x40],
    line: u16,
    cycle: u8,
}

impl Vic {
    pub(crate) fn new() -> Self {
        Vic {
            registers: [0; 0x40],
            line: 0,
            cycle: 0,
        }
    }

    pub(crate) fn tick(&mut self) {
        self.cycle += 1;
        if self.cycle == CYCLES_PER_LINE {
            self.cycle = 0;
            self.line = (self.line + 1) % LINES;
        }
    }

    pub(crate) fn read(&self, register: u8) -> u8 {
        let register = register & 0x3F;
        let value = self.registers[register as usize];
        match register {
            0x11 => value & 0x7F | (self.line >> 1) as u8 & 0x80,
            0x12 => self.line as u8,
            0x16 => value | 0xC0,
            0x18 => value | 0x01,
            0x19 => 0x70,
            0x1A | 0x20..=0x2E => value | 0xF0,
            0x1E | 0x1F => 0,
            0x2F.. => 0xFF,
            _ => value,
        }
    }

    pub(crate) fn write(&mut self, register: u8, value: u8) {
        self.registers[(register & 0x3F) as usize] = value;
    }
}
