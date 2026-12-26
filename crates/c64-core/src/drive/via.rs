//! The 6522 VIA: two ports, two timers and a shift register. The 1541 has two of them.

use serde::{Deserialize, Serialize};

// Bits of the interrupt registers.
const CA2: u8 = 0x01;
const CA1: u8 = 0x02;
const SHIFT: u8 = 0x04;
const CB2: u8 = 0x08;
const CB1: u8 = 0x10;
const TIMER_2: u8 = 0x20;
const TIMER_1: u8 = 0x40;

// Bits of the auxiliary control register.
const LATCH_A: u8 = 0x01;
const COUNT_PULSES: u8 = 0x20;
const TIMER_1_REPEATS: u8 = 0x40;
const TIMER_1_ON_PB7: u8 = 0x80;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Via {
    port_a: u8,
    port_b: u8,
    ddr_a: u8,
    ddr_b: u8,
    /// Port A as it was at the last CA1 edge.
    latched_a: u8,
    timer_1: u16,
    latch_1: u16,
    /// The counter shows its new value for a cycle before it goes on.
    loaded_1: bool,
    reload_1: bool,
    armed_1: bool,
    pb7: bool,
    timer_2: u16,
    latch_2: u8,
    loaded_2: bool,
    /// In shift modes 1, 4 and 5 the low byte reloads by itself.
    reload_2: bool,
    armed_2: bool,
    /// Whether it counted clock cycles in the last cycle: changes take a cycle.
    counting_2: bool,
    shift: u8,
    shift_count: u8,
    shift_delay: u16,
    control: u8,
    peripheral: u8,
    flags: u8,
    enabled: u8,
    ca1: bool,
}

impl Via {
    pub(super) fn new() -> Self {
        Via {
            port_a: 0,
            port_b: 0,
            ddr_a: 0,
            ddr_b: 0,
            latched_a: 0,
            timer_1: 0xFFFF,
            latch_1: 0xFFFF,
            loaded_1: false,
            reload_1: false,
            armed_1: false,
            pb7: true,
            timer_2: 0xFFFF,
            latch_2: 0xFF,
            loaded_2: false,
            reload_2: false,
            armed_2: false,
            counting_2: true,
            shift: 0,
            shift_count: 0,
            shift_delay: 0,
            control: 0,
            peripheral: 0,
            flags: 0,
            enabled: 0,
            ca1: false,
        }
    }

    /// The RESET line, which leaves the timers and the shift register alone.
    pub(super) fn reset(&mut self) {
        *self = Via {
            timer_1: self.timer_1,
            latch_1: self.latch_1,
            timer_2: self.timer_2,
            latch_2: self.latch_2,
            shift: self.shift,
            ca1: self.ca1,
            ..Via::new()
        };
    }

    pub(super) fn irq(&self) -> bool {
        self.flags & self.enabled != 0
    }

    /// Levels the chip puts on port A; undriven lines are high.
    pub(super) fn output_a(&self) -> u8 {
        self.port_a | !self.ddr_a
    }

    pub(super) fn output_b(&self) -> u8 {
        let mut value = self.port_b;
        let mut driven = self.ddr_b;
        if self.control & TIMER_1_ON_PB7 != 0 {
            value = value & 0x7F | (self.pb7 as u8) << 7;
            driven |= 0x80;
        }
        value | !driven
    }

    /// Level of the CA2 line, if it is an output.
    pub(super) fn ca2(&self) -> bool {
        self.peripheral & 0x0E != 0x0C
    }

    /// Level of the CB2 line, if it is an output.
    pub(super) fn cb2(&self) -> bool {
        self.peripheral & 0xE0 != 0xC0
    }

    /// Sets the CA1 input, which reacts to one kind of edge.
    pub(super) fn set_ca1(&mut self, level: bool, pins_a: u8) {
        if level != self.ca1 {
            self.ca1 = level;
            if level == (self.peripheral & 1 != 0) {
                self.flags |= CA1;
                self.latched_a = pins_a;
            }
        }
    }

    pub(super) fn tick(&mut self) {
        if self.reload_1 {
            self.reload_1 = false;
            self.timer_1 = self.latch_1;
        } else if self.loaded_1 {
            self.loaded_1 = false;
        } else {
            self.timer_1 = self.timer_1.wrapping_sub(1);
            if self.timer_1 == 0xFFFF {
                self.reload_1 = true;
                if self.armed_1 {
                    self.flags |= TIMER_1;
                    self.armed_1 = self.control & TIMER_1_REPEATS != 0;
                    self.pb7 ^= self.control & TIMER_1_ON_PB7 != 0;
                }
            }
        }

        if self.loaded_2 {
            self.loaded_2 = false;
        } else if self.reload_2 {
            self.reload_2 = false;
            self.timer_2 = self.timer_2 & 0xFF00 | self.latch_2 as u16;
        } else if self.counting_2 {
            self.timer_2 = self.timer_2.wrapping_sub(1);
            let shift_mode = self.control >> 2 & 7;
            self.reload_2 = matches!(shift_mode, 1 | 4 | 5) && self.timer_2 & 0xFF == 0xFF;
            if self.timer_2 == 0xFFFF && self.armed_2 {
                self.flags |= TIMER_2;
                self.armed_2 = false;
            }
        }
        self.counting_2 = self.control & COUNT_PULSES == 0;
        self.tick_shift();
    }

    /// Only the shift clocks made by the chip itself. Nothing is connected to CB1 in a 1541.
    fn tick_shift(&mut self) {
        let mode = self.control >> 2 & 7;
        if mode == 0 || mode & 3 == 3 || (self.shift_count == 0 && mode != 4) {
            return;
        }
        if self.shift_delay > 0 {
            self.shift_delay -= 1;
            return;
        }
        self.shift_delay = self.shift_period();
        // The input is not connected, and reads as high.
        let bit = if mode & 4 == 0 { 1 } else { self.shift >> 7 };
        self.shift = self.shift << 1 | bit;
        if mode != 4 {
            self.shift_count -= 1;
            if self.shift_count == 0 {
                self.flags |= SHIFT;
            }
        }
    }

    /// Cycles between shifts, minus one.
    fn shift_period(&self) -> u16 {
        if self.control >> 2 & 3 == 2 {
            1
        } else {
            (self.latch_2 as u16 + 2) * 2 - 1
        }
    }

    fn start_shift(&mut self) {
        self.flags &= !SHIFT;
        self.shift_count = 8;
        self.shift_delay = self.shift_period() + 1;
    }

    fn clear_port_flags(&mut self, edge: u8, second: u8, second_mode: u8) {
        self.flags &= !edge;
        // In the "independent" input modes the second flag stays.
        if second_mode & 5 != 1 {
            self.flags &= !second;
        }
    }

    /// Reads a register, given the levels on the port lines.
    pub(super) fn read(&mut self, register: u8, pins_a: u8, pins_b: u8) -> u8 {
        match register & 0x0F {
            0x0 => {
                self.clear_port_flags(CB1, CB2, self.peripheral >> 5);
                let mut value = pins_b & !self.ddr_b | self.port_b & self.ddr_b;
                if self.control & TIMER_1_ON_PB7 != 0 {
                    value = value & 0x7F | (self.pb7 as u8) << 7;
                }
                value
            }
            register @ (0x1 | 0xF) => {
                let latched = self.control & LATCH_A != 0 && self.flags & CA1 != 0;
                if register == 0x1 {
                    self.clear_port_flags(CA1, CA2, self.peripheral >> 1);
                }
                if latched { self.latched_a } else { pins_a }
            }
            0x2 => self.ddr_b,
            0x3 => self.ddr_a,
            0x4 => {
                self.flags &= !TIMER_1;
                self.timer_1 as u8
            }
            0x5 => (self.timer_1 >> 8) as u8,
            0x6 => self.latch_1 as u8,
            0x7 => (self.latch_1 >> 8) as u8,
            0x8 => {
                self.flags &= !TIMER_2;
                self.timer_2 as u8
            }
            0x9 => (self.timer_2 >> 8) as u8,
            0xA => {
                self.start_shift();
                self.shift
            }
            0xB => self.control,
            0xC => self.peripheral,
            0xD => self.flags | (self.irq() as u8) << 7,
            _ => self.enabled | 0x80,
        }
    }

    pub(super) fn write(&mut self, register: u8, value: u8) {
        match register & 0x0F {
            0x0 => {
                self.clear_port_flags(CB1, CB2, self.peripheral >> 5);
                self.port_b = value;
            }
            register @ (0x1 | 0xF) => {
                if register == 0x1 {
                    self.clear_port_flags(CA1, CA2, self.peripheral >> 1);
                }
                self.port_a = value;
            }
            0x2 => self.ddr_b = value,
            0x3 => self.ddr_a = value,
            0x4 | 0x6 => self.latch_1 = self.latch_1 & 0xFF00 | value as u16,
            0x5 => {
                self.latch_1 = (value as u16) << 8 | self.latch_1 & 0xFF;
                self.timer_1 = self.latch_1;
                self.loaded_1 = true;
                self.reload_1 = false;
                self.armed_1 = true;
                self.pb7 = self.control & TIMER_1_ON_PB7 == 0;
                self.flags &= !TIMER_1;
            }
            0x7 => {
                self.latch_1 = (value as u16) << 8 | self.latch_1 & 0xFF;
                self.flags &= !TIMER_1;
            }
            0x8 => self.latch_2 = value,
            0x9 => {
                self.timer_2 = (value as u16) << 8 | self.latch_2 as u16;
                self.loaded_2 = true;
                self.reload_2 = false;
                self.armed_2 = true;
                self.flags &= !TIMER_2;
            }
            0xA => {
                self.shift = value;
                self.start_shift();
            }
            0xB => self.control = value,
            0xC => self.peripheral = value,
            0xD => self.flags &= !value,
            _ => {
                if value & 0x80 != 0 {
                    self.enabled |= value & 0x7F;
                } else {
                    self.enabled &= !value;
                }
            }
        }
    }
}
