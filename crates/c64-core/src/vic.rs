//! MOS 6569 (PAL VIC-II), stepped by clock cycle.
//!
//! Timing follows Christian Bauer's "The MOS 6567/6569 video controller (VIC-II)": cycles in a
//! line are numbered 1-63 as there. So far it does standard text mode, scrolling, borders and
//! raster interrupts. The other modes, sprites and the light pen arrive in phase 4.

use crate::machine::{CYCLES_PER_LINE, LINES};
use crate::video::{FRAME_HEIGHT, FRAME_WIDTH};

const FIRST_BADLINE: u16 = 0x30;
const LAST_BADLINE: u16 = 0xF7;
/// First raster line and cycle inside the visible frame.
const FRAME_TOP: u16 = 16;
const FRAME_LEFT: u8 = 13;

const IRQ_RASTER: u8 = 0x01;

/// What the VIC-II can reach. `bank` is the 16 KiB bank number chosen by CIA 2.
pub(crate) struct VicBus<'a> {
    pub ram: &'a [u8; 0x10000],
    pub character: &'a [u8; 0x1000],
    pub color_ram: &'a [u8; 0x400],
    pub bank: u8,
}

impl VicBus<'_> {
    fn read(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        // The character ROM shows up in banks 0 and 2.
        if self.bank & 1 == 0 && addr & 0x3000 == 0x1000 {
            self.character[(addr & 0xFFF) as usize]
        } else {
            self.ram[(self.bank as usize) << 14 | addr as usize]
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Vic {
    registers: [u8; 0x40],
    raster: u16,
    /// 1-63.
    cycle: u8,
    /// The raster counter resets to 0 one cycle later than it otherwise counts.
    wrapping: bool,
    raster_matched: bool,
    irq_flags: u8,

    /// The display was enabled at some point in line $30, which allows badlines.
    badlines_allowed: bool,
    badline: bool,
    /// Cycles for which BA has been low.
    ba_low: u8,

    /// Display state, as opposed to idle state.
    display: bool,
    vc: u16,
    vc_base: u16,
    rc: u8,
    /// Position in the line buffer.
    column: usize,
    chars: [u8; 40],
    colors: [u8; 40],

    /// Pattern and colour fetched in the last cycle, waiting to enter the shift register.
    fetched: Option<(u8, u8)>,
    shift: u8,
    shift_color: u8,
    vertical_border: bool,
    main_border: bool,

    drawing: Vec<u8>,
    finished: Vec<u8>,
    frames: u64,
}

impl Vic {
    pub(crate) fn new() -> Self {
        Vic {
            registers: [0; 0x40],
            raster: 0,
            cycle: 0,
            wrapping: false,
            raster_matched: true,
            irq_flags: 0,
            badlines_allowed: false,
            badline: false,
            ba_low: 0,
            display: false,
            vc: 0,
            vc_base: 0,
            rc: 0,
            column: 0,
            chars: [0; 40],
            colors: [0; 40],
            fetched: None,
            shift: 0,
            shift_color: 0,
            vertical_border: true,
            main_border: true,
            drawing: vec![0; FRAME_WIDTH * FRAME_HEIGHT],
            finished: vec![0; FRAME_WIDTH * FRAME_HEIGHT],
            frames: 0,
        }
    }

    /// The last complete frame, as colour numbers.
    pub(crate) fn frame(&self) -> &[u8] {
        &self.finished
    }

    /// Frames completed since power-on.
    pub(crate) fn frames(&self) -> u64 {
        self.frames
    }

    pub(crate) fn irq(&self) -> bool {
        self.irq_flags & self.registers[0x1A] & 0x0F != 0
    }

    /// The BA line. While it is low, the CPU must stop at its next read.
    pub(crate) fn bus_available(&self) -> bool {
        self.ba_low == 0
    }

    /// Offset of the screen memory in the current bank.
    pub(crate) fn screen_base(&self) -> u16 {
        (self.registers[0x18] as u16 & 0xF0) << 6
    }

    fn display_enabled(&self) -> bool {
        self.registers[0x11] & 0x10 != 0
    }

    fn raster_compare(&self) -> u16 {
        (self.registers[0x11] as u16 & 0x80) << 1 | self.registers[0x12] as u16
    }

    pub(crate) fn read(&self, register: u8) -> u8 {
        let register = register & 0x3F;
        let value = self.registers[register as usize];
        match register {
            0x11 => value & 0x7F | (self.raster >> 1) as u8 & 0x80,
            0x12 => self.raster as u8,
            0x16 => value | 0xC0,
            0x18 => value | 0x01,
            0x19 => self.irq_flags | 0x70 | (self.irq() as u8) << 7,
            0x1A | 0x20..=0x2E => value | 0xF0,
            // Light pen and sprite collisions, from phase 4.
            0x13 | 0x14 | 0x1E | 0x1F => 0,
            0x2F.. => 0xFF,
            _ => value,
        }
    }

    pub(crate) fn write(&mut self, register: u8, value: u8) {
        let register = register & 0x3F;
        if register == 0x19 {
            self.irq_flags &= !value & 0x0F;
            return;
        }
        self.registers[register as usize] = value;
        if register == 0x11 || register == 0x12 {
            // Moving the compare value onto the current line also counts.
            self.compare_raster();
        }
    }

    fn compare_raster(&mut self) {
        let matched = self.raster == self.raster_compare();
        if matched && !self.raster_matched {
            self.irq_flags |= IRQ_RASTER;
        }
        self.raster_matched = matched;
    }

    /// Runs one clock cycle.
    pub(crate) fn tick(&mut self, bus: &VicBus) {
        self.advance_beam();
        self.update_badline();
        self.draw();

        match self.cycle {
            14 => {
                self.vc = self.vc_base;
                self.column = 0;
                if self.badline {
                    self.rc = 0;
                }
            }
            58 => {
                if self.rc == 7 {
                    self.vc_base = self.vc;
                    self.display = self.badline;
                }
                if self.display {
                    self.rc = (self.rc + 1) & 7;
                }
            }
            63 => self.update_vertical_border(),
            _ => {}
        }
        if (16..=55).contains(&self.cycle) {
            self.fetch_pattern(bus);
        }
        if self.badline && (15..=54).contains(&self.cycle) {
            self.fetch_character(bus);
        }
    }

    fn advance_beam(&mut self) {
        self.cycle += 1;
        if self.cycle > CYCLES_PER_LINE {
            self.cycle = 1;
            if self.raster == LINES - 1 {
                self.wrapping = true;
            } else {
                self.raster += 1;
            }
        } else if self.cycle == 2 && self.wrapping {
            self.wrapping = false;
            self.raster = 0;
            self.vc_base = 0;
            self.badlines_allowed = false;
            std::mem::swap(&mut self.drawing, &mut self.finished);
            self.frames += 1;
        }
        self.compare_raster();
    }

    fn update_badline(&mut self) {
        if self.raster == FIRST_BADLINE && self.display_enabled() {
            self.badlines_allowed = true;
        }
        self.badline = self.badlines_allowed
            && (FIRST_BADLINE..=LAST_BADLINE).contains(&self.raster)
            && self.raster as u8 & 7 == self.registers[0x11] & 7;
        if self.badline {
            self.display = true;
        }
        if self.badline && (12..=54).contains(&self.cycle) {
            self.ba_low = self.ba_low.saturating_add(1);
        } else {
            self.ba_low = 0;
        }
    }

    /// Reads a character code and its colour into the line buffer.
    fn fetch_character(&mut self, bus: &VicBus) {
        // The CPU only gives up the bus three cycles after BA goes low.
        self.chars[self.column] = if self.ba_low > 3 {
            bus.read(self.screen_base() | self.vc)
        } else {
            0xFF
        };
        self.colors[self.column] = bus.color_ram[self.vc as usize];
    }

    /// Reads eight pixels.
    fn fetch_pattern(&mut self, bus: &VicBus) {
        if !self.display {
            self.fetched = Some((bus.read(0x3FFF), 0));
            return;
        }
        let base = (self.registers[0x18] as u16 & 0x0E) << 10;
        let char = self.chars[self.column] as u16;
        let pattern = bus.read(base | char << 3 | self.rc as u16);
        self.fetched = Some((pattern, self.colors[self.column]));
        self.vc = (self.vc + 1) & 0x3FF;
        // The last access is in cycle 55, after which the column is reset before use.
        self.column = (self.column + 1).min(39);
    }

    fn vertical_limits(&self) -> (u16, u16) {
        if self.registers[0x11] & 0x08 != 0 {
            (51, 251)
        } else {
            (55, 247)
        }
    }

    fn update_vertical_border(&mut self) {
        let (top, bottom) = self.vertical_limits();
        if self.raster == bottom {
            self.vertical_border = true;
        } else if self.raster == top && self.display_enabled() {
            self.vertical_border = false;
        }
    }

    /// Outputs eight pixels. Cycle 17 draws the first ones of the display, at X = 24.
    fn draw(&mut self) {
        let first_x = self.cycle as i16 * 8 - 112;
        let x_scroll = self.registers[0x16] as usize & 7;
        let (left, right) = if self.registers[0x16] & 0x08 != 0 {
            (24, 344)
        } else {
            (31, 335)
        };
        let border = self.registers[0x20] & 0x0F;
        let background = self.registers[0x21] & 0x0F;

        let mut pixels = [0; 8];
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let x = first_x + i as i16;
            if x == right {
                self.main_border = true;
            }
            if x == left {
                self.update_vertical_border();
                if !self.vertical_border {
                    self.main_border = false;
                }
            }
            if i == x_scroll
                && let Some((pattern, color)) = self.fetched.take()
            {
                self.shift = pattern;
                self.shift_color = color;
            }
            *pixel = if self.main_border {
                border
            } else if self.shift & 0x80 != 0 && !self.vertical_border {
                self.shift_color
            } else {
                background
            };
            self.shift <<= 1;
        }

        let row = self.raster.wrapping_sub(FRAME_TOP) as usize;
        let column = self.cycle.wrapping_sub(FRAME_LEFT) as usize * 8;
        if row < FRAME_HEIGHT && column < FRAME_WIDTH {
            let start = row * FRAME_WIDTH + column;
            self.drawing[start..start + 8].copy_from_slice(&pixels);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Setup {
        vic: Vic,
        ram: Box<[u8; 0x10000]>,
        character: Box<[u8; 0x1000]>,
        color_ram: Box<[u8; 0x400]>,
    }

    impl Setup {
        /// Text screen at $0400 filled with character 1, whose rows are $80 to $87.
        fn new(control1: u8, control2: u8) -> Self {
            let mut vic = Vic::new();
            vic.write(0x11, control1);
            vic.write(0x16, control2);
            vic.write(0x18, 0x14);
            vic.write(0x20, 14);
            vic.write(0x21, 6);
            let mut ram = Box::new([0; 0x10000]);
            ram[0x0400..0x07E8].fill(1);
            let mut character = Box::new([0; 0x1000]);
            for row in 0..8 {
                character[8 + row] = 0x80 | row as u8;
            }
            Setup {
                vic,
                ram,
                character,
                color_ram: Box::new([1; 0x400]),
            }
        }

        fn tick(&mut self) {
            self.vic.tick(&VicBus {
                ram: &self.ram,
                character: &self.character,
                color_ram: &self.color_ram,
                bank: 0,
            });
        }

        fn frames(&mut self, count: u64) {
            let end = self.vic.frames() + count;
            while self.vic.frames() < end {
                self.tick();
            }
        }

        fn pixel(&self, x: usize, y: usize) -> u8 {
            self.vic.frame()[y * FRAME_WIDTH + x]
        }
    }

    /// Top left of the display in the frame: a 32 pixel border, and line 51.
    const LEFT: usize = 32;
    const TOP: usize = 35;

    #[test]
    fn frame_length() {
        let mut s = Setup::new(0x1B, 0x08);
        s.frames(1);
        let mut cycles = 0;
        let end = s.vic.frames() + 1;
        while s.vic.frames() < end {
            s.tick();
            cycles += 1;
        }
        assert_eq!(cycles, 63 * 312);
    }

    #[test]
    fn draws_text_inside_the_border() {
        let mut s = Setup::new(0x1B, 0x08);
        s.frames(2);
        for (x, y, color) in [
            (LEFT, TOP - 1, 14),
            (LEFT - 1, TOP, 14),
            (LEFT, TOP, 1),
            (LEFT + 1, TOP, 6),
            (LEFT + 7, TOP + 1, 1),
            (LEFT + 312, TOP + 199, 1),
            (LEFT + 319, TOP + 199, 1),
            (LEFT + 320, TOP + 199, 14),
            (LEFT, TOP + 200, 14),
        ] {
            assert_eq!(s.pixel(x, y), color, "at {x},{y}");
        }
    }

    #[test]
    fn narrow_borders_cover_the_edges() {
        let mut s = Setup::new(0x13, 0x00);
        s.frames(2);
        assert_eq!(s.pixel(LEFT + 6, TOP + 4), 14);
        assert_eq!(s.pixel(LEFT + 8, TOP + 3), 14);
        assert_eq!(s.pixel(LEFT + 8, TOP + 4), 1);
        assert_eq!(s.pixel(LEFT + 304, TOP + 100), 1);
        assert_eq!(s.pixel(LEFT + 311, TOP + 100), 14);
        assert_eq!(s.pixel(LEFT + 8, TOP + 195), 1);
        assert_eq!(s.pixel(LEFT + 8, TOP + 196), 14);
    }

    #[test]
    fn scrolls() {
        let mut s = Setup::new(0x1D, 0x0B);
        s.frames(2);
        assert_eq!(s.pixel(LEFT, TOP + 2), 6);
        assert_eq!(s.pixel(LEFT + 3, TOP + 2), 1);
        // Row 1 of the character has its last pixel set too.
        assert_eq!(s.pixel(LEFT + 10, TOP + 2), 6);
        assert_eq!(s.pixel(LEFT + 10, TOP + 3), 1);
    }

    #[test]
    fn blanked_screen_is_all_border_without_badlines() {
        let mut s = Setup::new(0x0B, 0x08);
        s.frames(1);
        let end = s.vic.frames() + 1;
        while s.vic.frames() < end {
            s.tick();
            assert!(s.vic.bus_available());
        }
        assert!(s.vic.frame().iter().all(|&c| c == 14));
    }

    #[test]
    fn badlines_take_the_bus_for_43_cycles() {
        let mut s = Setup::new(0x1B, 0x08);
        s.frames(1);
        let mut lines = Vec::new();
        let end = s.vic.frames() + 1;
        while s.vic.frames() < end {
            s.tick();
            if !s.vic.bus_available() {
                match lines.last_mut() {
                    Some((line, _, count)) if *line == s.vic.raster => *count += 1,
                    _ => lines.push((s.vic.raster, s.vic.cycle, 1)),
                }
            }
        }
        let expected: Vec<_> = (0..25).map(|n| (0x33 + n * 8, 12, 43)).collect();
        assert_eq!(lines, expected);
    }

    #[test]
    fn raster_interrupt_timing() {
        for (line, cycle) in [(100u16, 1), (300, 1), (0, 2)] {
            let mut s = Setup::new(0x1B | (line >> 1) as u8 & 0x80, 0x08);
            s.vic.write(0x12, line as u8);
            s.vic.write(0x1A, 1);
            s.frames(1);
            s.vic.write(0x19, 0xFF);
            // Leave the line first, in case it is the current one.
            for _ in 0..70 {
                s.tick();
            }
            assert!(!s.vic.irq());
            while !s.vic.irq() {
                s.tick();
            }
            assert_eq!((s.vic.raster, s.vic.cycle), (line, cycle));
            assert_eq!(s.vic.read(0x19), 0xF1);
            s.vic.write(0x19, 1);
            assert!(!s.vic.irq());
        }
    }
}
