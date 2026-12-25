//! The assembled computer.

use crate::bus::Bus;
use crate::cia::CiaModel;
use crate::cpu::{Cpu, Pins};
use crate::memory::{Cartridge, Memory, Roms};

// PAL timing.
pub const CLOCK_HZ: u32 = 985_248;
pub const CYCLES_PER_LINE: u8 = 63;
pub const LINES: u16 = 312;
/// Clock cycles per 50 Hz mains cycle, which drives the CIAs' time-of-day clocks.
pub(crate) const TOD_PERIOD: u32 = CLOCK_HZ / 50;

pub struct C64 {
    pub cpu: Cpu,
    pub memory: Memory,
    cia_model: CiaModel,
}

impl C64 {
    pub fn new(roms: Roms, cartridge: Option<Cartridge>, cia_model: CiaModel) -> Self {
        C64 {
            cpu: Cpu::new(),
            memory: Memory::new(roms, cartridge, cia_model),
            cia_model,
        }
    }

    pub fn reset(&mut self) {
        self.cpu.reset();
        self.memory.reset(self.cia_model);
    }

    /// Cycles run since power-on.
    pub fn cycle(&self) -> u64 {
        self.memory.cycle
    }

    /// Runs one clock cycle.
    pub fn tick(&mut self) {
        let memory = &mut self.memory;
        memory.cia1.tick();
        memory.cia2.tick();
        memory.vic.tick();
        let pins = Pins {
            irq: memory.cia1.irq(),
            nmi: memory.cia2.irq(),
            rdy: true,
        };
        self.cpu.tick(memory, pins);
        memory.cycle += 1;
    }

    /// Reads as the CPU would, including any side effects.
    pub fn peek(&mut self, addr: u16) -> u8 {
        self.memory.read(addr)
    }
}
