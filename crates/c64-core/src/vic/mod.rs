//! The VIC-II video chip, stepped by clock cycle.
//!
//! Timing follows Christian Bauer's "The MOS 6567/6569 video controller (VIC-II)", and cycles in
//! a line are numbered from 1 as there. Details below the cycle level are checked against the VICE
//! project's test programs. This file has the registers and memory access; `draw` makes pixels.

mod draw;
mod model;
#[cfg(test)]
mod tests;

use crate::video::FRAME_WIDTH;
use draw::Pixels;
pub use model::{Timing, VicModel};
use serde::{Deserialize, Serialize};

const FIRST_BADLINE: u16 = 0x30;
const LAST_BADLINE: u16 = 0xF7;

const IRQ_RASTER: u8 = 0x01;
const IRQ_BACKGROUND: u8 = 0x02;
const IRQ_SPRITES: u8 = 0x04;
const IRQ_LIGHT_PEN: u8 = 0x08;

// Register numbers.
const CONTROL_1: usize = 0x11;
const RASTER: usize = 0x12;
const SPRITE_ENABLE: usize = 0x15;
const CONTROL_2: usize = 0x16;
const SPRITE_EXPAND_Y: usize = 0x17;
const POINTERS: usize = 0x18;
const SPRITE_PRIORITY: usize = 0x1B;
const SPRITE_MULTICOLOR: usize = 0x1C;
const SPRITE_EXPAND_X: usize = 0x1D;

// Bits of the control registers.
const RSEL: u8 = 0x08;
const DEN: u8 = 0x10;
const BMM: u8 = 0x20;
const ECM: u8 = 0x40;
const CSEL: u8 = 0x08;
const MCM: u8 = 0x10;

/// What the VIC-II can reach. `bank` is the 16 KiB bank number chosen by CIA 2.
pub(crate) struct VicBus<'a> {
    pub ram: &'a [u8; 0x10000],
    pub character: &'a [u8; 0x1000],
    pub color_ram: &'a [u8; 0x400],
    pub bank: u8,
    /// In a cartridge's Ultimax mode there is no character ROM. Instead the last 4 KiB of the
    /// cartridge's ROM appear at the end of every bank.
    pub ultimax: bool,
    pub ultimax_rom: Option<&'a [u8; 0x2000]>,
    /// What the stopping CPU has on the data bus, which the VIC-II picks up when it reads
    /// before the CPU has let go.
    pub cpu_data: u8,
}

impl VicBus<'_> {
    /// The character ROM shows up in banks 0 and 2.
    fn is_character_rom(&self, addr: u16) -> bool {
        !self.ultimax && self.bank & 1 == 0 && addr & 0x3000 == 0x1000
    }

    fn read(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        if self.is_character_rom(addr) {
            self.character[(addr & 0xFFF) as usize]
        } else if let (0x3000, Some(rom)) = (addr & 0x3000, self.ultimax_rom) {
            rom[(addr & 0xFFF | 0x1000) as usize]
        } else {
            self.ram[(self.bank as usize) << 14 | addr as usize]
        }
    }
}

/// Memory access state of one sprite.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Sprite {
    /// Data is being read for this sprite.
    dma: bool,
    /// Position in the 63 bytes of data, and its value at the start of the line.
    mc: u8,
    mc_base: u8,
    /// Y expansion flip-flop. While clear, the current row will be repeated.
    advance: bool,
    pointer: u8,
    data: u32,
}

impl Sprite {
    fn latch(&mut self, value: u8) {
        self.data = self.data << 8 & 0xFF_FFFF | value as u32;
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Vic {
    model: VicModel,
    #[serde(with = "crate::state::bytes")]
    registers: [u8; 0x40],
    raster: u16,
    /// Counts from 1.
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
    refresh: u8,
    /// Last value read in the first half of a cycle, which the CPU sees on an open bus.
    phi1_data: u8,

    /// Display state, as opposed to idle state.
    display: bool,
    vc: u16,
    vc_base: u16,
    rc: u8,
    #[serde(with = "crate::state::bytes")]
    chars: [u8; 40],
    #[serde(with = "crate::state::bytes")]
    colors: [u8; 40],
    pattern: u8,
    /// Control register 1 as it was one cycle earlier.
    old_control_1: u8,

    sprites: [Sprite; 8],
    /// Sprites that are shown on this line, one bit each.
    sprites_shown: u8,
    sprite_collisions: u8,
    background_collisions: u8,
    /// A collision register was read, and clears itself (0x1E or 0x1F).
    collisions_read: u8,
    /// The one that was cleared in the previous cycle.
    collisions_cleared: u8,

    /// Set when the raster line matches the bottom edge, and moved to `vertical_border` at the
    /// left border or the start of a line.
    vertical_border_next: bool,
    vertical_border: bool,
    main_border: bool,

    light_pen_line: bool,
    light_pen_triggered: bool,
    /// The input fell in this cycle. The chip notices in the next one.
    light_pen_edge: bool,
    light_pen: (u8, u8),

    pixels: Pixels,
    drawing: Vec<u8>,
    finished: Vec<u8>,
    frames: u64,
}

impl Vic {
    pub(crate) fn new(model: VicModel) -> Self {
        let size = FRAME_WIDTH * model.timing().frame_height;
        Vic {
            model,
            registers: [0; 0x40],
            raster: 0,
            cycle: 0,
            wrapping: false,
            raster_matched: true,
            irq_flags: 0,
            badlines_allowed: false,
            badline: false,
            ba_low: 0,
            refresh: 0xFF,
            phi1_data: 0,
            display: false,
            vc: 0,
            vc_base: 0,
            rc: 0,
            chars: [0; 40],
            colors: [0; 40],
            pattern: 0,
            old_control_1: 0,
            sprites: [Sprite {
                advance: true,
                ..Sprite::default()
            }; 8],
            sprites_shown: 0,
            sprite_collisions: 0,
            background_collisions: 0,
            collisions_read: 0,
            collisions_cleared: 0,
            vertical_border_next: true,
            vertical_border: true,
            main_border: true,
            light_pen_line: true,
            light_pen_triggered: false,
            light_pen_edge: false,
            light_pen: (0, 0),
            pixels: Pixels::default(),
            drawing: vec![0; size],
            finished: vec![0; size],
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

    pub(crate) fn phi1_data(&self) -> u8 {
        self.phi1_data
    }

    /// Offset of the screen memory in the current bank.
    pub(crate) fn screen_base(&self) -> u16 {
        (self.registers[POINTERS] as u16 & 0xF0) << 6
    }

    fn raster_compare(&self) -> u16 {
        (self.registers[CONTROL_1] as u16 & 0x80) << 1 | self.registers[RASTER] as u16
    }

    pub(crate) fn read(&mut self, register: u8) -> u8 {
        let value = self.read_register(register);
        self.see_cpu_access(value);
        value
    }

    /// A sprite without an access of its own latches what passes on the bus, which is the CPU
    /// reading or writing the chip.
    fn see_cpu_access(&mut self, value: u8) {
        if let Some((n, _)) = self.sprite_slot()
            && !(self.sprites[n].dma && self.ba_low > 3)
        {
            let data = &mut self.sprites[n].data;
            *data = *data & 0xFF_FF00 | value as u32;
        }
    }

    fn read_register(&mut self, register: u8) -> u8 {
        let register = register & 0x3F;
        let value = self.registers[register as usize];
        match register {
            0x11 => value & 0x7F | (self.raster >> 1) as u8 & 0x80,
            0x12 => self.raster as u8,
            0x13 => self.light_pen.0,
            0x14 => self.light_pen.1,
            0x16 => value | 0xC0,
            0x18 => value | 0x01,
            0x19 => self.irq_flags | 0x70 | (self.irq() as u8) << 7,
            0x1A | 0x20..=0x2E => value | 0xF0,
            0x1E => {
                self.collisions_read = 0x1E;
                self.sprite_collisions
            }
            0x1F => {
                self.collisions_read = 0x1F;
                self.background_collisions
            }
            0x2F.. => 0xFF,
            _ => value,
        }
    }

    pub(crate) fn write(&mut self, register: u8, value: u8) {
        self.see_cpu_access(value);
        let register = (register & 0x3F) as usize;
        match register {
            0x13 | 0x14 | 0x1E | 0x1F => return,
            0x19 => {
                self.irq_flags &= !value & 0x0F;
                return;
            }
            SPRITE_EXPAND_Y => self.write_expand_y(value),
            0x20..=0x2E => self.pixels.written_color = Some(register as u8 - 0x20),
            _ => {}
        }
        self.registers[register] = value;
    }

    /// Clearing a sprite's Y expansion lets it advance again at once. In cycle 15 that collides
    /// with the chip's own update of the data position ("sprite crunch").
    fn write_expand_y(&mut self, value: u8) {
        for (n, sprite) in self.sprites.iter_mut().enumerate() {
            if value & 1 << n == 0 && !sprite.advance {
                if self.cycle == 15 {
                    let (mc, base) = (sprite.mc, sprite.mc_base);
                    sprite.mc = 0x2A & base & mc | 0x15 & (base | mc);
                }
                sprite.advance = true;
            }
        }
    }

    /// Level of the light pen input. A falling edge records the beam position, once a frame.
    pub(crate) fn set_light_pen(&mut self, level: bool) {
        self.light_pen_edge |= self.light_pen_line && !level;
        self.light_pen_line = level;
    }

    fn trigger_light_pen(&mut self) {
        if self.light_pen_triggered {
            return;
        }
        self.light_pen_triggered = true;
        // The chip ignores the light pen in the last line, except in its first cycle.
        let timing = self.model.timing();
        if self.raster != timing.lines - 1 || self.cycle == 1 && !self.wrapping {
            let delay = if self.model.is_new() { 2 } else { 4 };
            let x = timing.beam_x(self.cycle, 0) + delay;
            self.light_pen = ((x / 2) as u8, self.raster as u8);
            self.irq_flags |= IRQ_LIGHT_PEN;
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
        // Before the line changes, so that a write in the last cycle counts.
        self.check_display_enable();
        self.advance_beam();
        self.phi1_data = self.read_phi1(bus);
        self.update_borders();
        self.draw();
        self.update_sprites();
        self.update_badline();
        self.update_counters();
        self.update_ba();
        self.read_phi2(bus);
        self.old_control_1 = self.registers[CONTROL_1];
    }

    fn advance_beam(&mut self) {
        let timing = self.model.timing();
        self.cycle += 1;
        if self.cycle > timing.cycles_per_line {
            self.cycle = 1;
            if self.raster == timing.lines - 1 {
                self.wrapping = true;
            } else {
                self.raster += 1;
            }
        } else if self.cycle == 2 && self.wrapping {
            self.wrapping = false;
            self.raster = 0;
            self.vc_base = 0;
            self.refresh = 0xFF;
            self.badlines_allowed = false;
            if timing.frame_end() == 0 {
                self.finish_frame();
            }
        } else if self.cycle == 2 && self.raster > 0 && self.raster == timing.frame_end() {
            self.finish_frame();
        }
        if self.cycle == 2 && self.raster == 0 && !self.wrapping {
            self.light_pen_triggered = false;
            if !self.light_pen_line {
                self.trigger_light_pen();
                self.light_pen.0 = 0xD1;
            }
        }
        if std::mem::take(&mut self.light_pen_edge) {
            self.trigger_light_pen();
        }
        self.compare_raster();
    }

    /// Cycles since another one, in this line or the one before.
    fn since(&self, cycle: u8) -> u8 {
        if self.cycle >= cycle {
            self.cycle - cycle
        } else {
            self.cycle + self.model.timing().cycles_per_line - cycle
        }
    }

    fn finish_frame(&mut self) {
        std::mem::swap(&mut self.drawing, &mut self.finished);
        self.frames += 1;
    }

    /// The sprite whose data is read in this cycle, and whether it is the second of its two
    /// cycles. Sprites 3-7 fall in the next line.
    fn sprite_slot(&self) -> Option<(usize, bool)> {
        let offset = self.since(self.model.timing().sprite_cycle);
        (offset < 16).then_some((offset as usize / 2, offset % 2 == 1))
    }

    /// The access in the first half of the cycle, which never disturbs the CPU.
    fn read_phi1(&mut self, bus: &VicBus) -> u8 {
        if let Some((n, second)) = self.sprite_slot() {
            if !second {
                let pointer = bus.read(self.screen_base() | 0x3F8 | n as u16);
                self.sprites[n].pointer = pointer;
                return pointer;
            }
            if self.sprites[n].dma {
                return self.read_sprite_byte(n, bus);
            }
            let value = bus.read(0x3FFF);
            self.sprites[n].latch(value);
            return value;
        }
        match self.cycle {
            11..=15 => {
                let value = bus.read(0x3F00 | self.refresh as u16);
                self.refresh = self.refresh.wrapping_sub(1);
                value
            }
            16..=55 => {
                let control_1 = self.registers[CONTROL_1];
                let control_1 = if self.model.is_new() {
                    self.old_control_1
                } else {
                    control_1
                };
                let mut addr = self.pattern_address(control_1);
                // In the cycle after a mode ends, some address lines still have their old state.
                // RAM latches them early in the cycle, and the ROM follows them to the end.
                let ending = if self.model.is_new() {
                    0
                } else {
                    self.old_control_1 & !control_1
                };
                let rom = bus.is_character_rom(addr);
                if ending & BMM != 0 {
                    let old = self.pattern_address(self.old_control_1);
                    addr = if rom { addr & 0x3F00 | old & 0xFF } else { old };
                }
                let multicolor = self.registers[CONTROL_2] & MCM != 0;
                if ending & ECM != 0 && (rom || multicolor) {
                    addr &= 0x39FF;
                }
                self.pattern = bus.read(addr);
                if self.display {
                    self.vc = (self.vc + 1) & 0x3FF;
                }
                self.pattern
            }
            _ => bus.read(0x3FFF),
        }
    }

    /// Position in the line buffer. Like VC it only advances in display state, so it lags behind
    /// the column when a badline starts late.
    fn buffer_index(&self) -> usize {
        (self.vc.wrapping_sub(self.vc_base) & 0x3FF) as usize
    }

    /// Address of the next eight pixels.
    fn pattern_address(&self, control_1: u8) -> u16 {
        let mut addr = if !self.display {
            // A badline that starts in this very cycle disturbs the idle address.
            if self.badline_condition() {
                0x38FF
            } else {
                0x3FFF
            }
        } else if control_1 & BMM != 0 {
            (self.registers[POINTERS] as u16 & 0x08) << 10 | self.vc << 3 | self.rc as u16
        } else {
            let base = (self.registers[POINTERS] as u16 & 0x0E) << 10;
            base | (self.chars[self.buffer_index()] as u16) << 3 | self.rc as u16
        };
        if control_1 & ECM != 0 {
            addr &= 0x39FF;
        }
        addr
    }

    fn read_sprite_byte(&mut self, n: usize, bus: &VicBus) -> u8 {
        let sprite = &mut self.sprites[n];
        let value = bus.read((sprite.pointer as u16) << 6 | sprite.mc as u16);
        sprite.mc = (sprite.mc + 1) & 0x3F;
        sprite.latch(value);
        value
    }

    /// Accesses in the second half of the cycle, for which the CPU has been stopped.
    fn read_phi2(&mut self, bus: &VicBus) {
        // The CPU only gives up the bus three cycles after BA goes low.
        let owns_bus = self.ba_low > 3;
        if let Some((n, _)) = self.sprite_slot() {
            let sprite = &mut self.sprites[n];
            if sprite.dma && owns_bus {
                self.read_sprite_byte(n, bus);
            } else {
                // The latch works even without an access of its own, and sees an idle bus.
                sprite.latch(0xFF);
                if sprite.dma {
                    sprite.mc = (sprite.mc + 1) & 0x3F;
                }
            }
        } else if self.badline && (15..=54).contains(&self.cycle) {
            let index = self.buffer_index();
            if owns_bus {
                self.chars[index] = bus.read(self.screen_base() | self.vc);
                self.colors[index] = bus.color_ram[self.vc as usize];
            } else {
                self.chars[index] = 0xFF;
                self.colors[index] = bus.cpu_data & 0x0F;
            }
        }
    }

    fn update_borders(&mut self) {
        let control_1 = self.registers[CONTROL_1];
        let wide = self.registers[CONTROL_2] & CSEL != 0;
        let (top, bottom) = if control_1 & RSEL != 0 {
            (51, 251)
        } else {
            (55, 247)
        };

        if self.cycle == if wide { 17 } else { 18 } {
            if self.raster == bottom {
                self.vertical_border_next = true;
            }
            self.vertical_border = self.vertical_border_next;
            if !self.vertical_border {
                self.main_border = false;
            }
        }
        if self.cycle == if wide { 57 } else { 56 } {
            self.main_border = true;
        }

        if self.raster == top && control_1 & DEN != 0 {
            self.vertical_border = false;
            self.vertical_border_next = false;
        }
        if self.raster == bottom {
            self.vertical_border_next = true;
        }
        if self.cycle == 1 {
            self.vertical_border = self.vertical_border_next;
        }
    }

    fn update_sprites(&mut self) {
        match self.collisions_read {
            0x1E => self.sprite_collisions = 0,
            0x1F => self.background_collisions = 0,
            _ => {}
        }
        self.collisions_cleared = std::mem::take(&mut self.collisions_read);

        let timing = self.model.timing();
        // The chip checks in two cycles which sprites need data.
        let checks = timing.sprite_cycle - 3..=timing.sprite_cycle - 2;
        if self.cycle != 16 && !(55..=timing.show_cycle).contains(&self.cycle) {
            return;
        }
        let line = self.raster as u8;
        let enabled = self.registers[SPRITE_ENABLE];
        let expanded = self.registers[SPRITE_EXPAND_Y];
        for n in 0..8 {
            let bit = 1 << n;
            let matches = enabled & bit != 0 && self.registers[n * 2 + 1] == line;
            let sprite = &mut self.sprites[n];
            if self.cycle == 16 && sprite.advance {
                sprite.mc_base = sprite.mc;
                if sprite.mc_base == 63 {
                    sprite.dma = false;
                }
            }
            if checks.contains(&self.cycle) && matches && !sprite.dma {
                sprite.dma = true;
                sprite.mc_base = 0;
                sprite.advance = true;
            }
            if self.cycle == 56 && sprite.dma && expanded & bit != 0 {
                sprite.advance = !sprite.advance;
            }
            if self.cycle == timing.show_cycle {
                sprite.mc = sprite.mc_base;
                if !sprite.dma {
                    self.sprites_shown &= !bit;
                } else if matches {
                    self.sprites_shown |= bit;
                }
            }
        }
    }

    fn check_display_enable(&mut self) {
        if self.raster == FIRST_BADLINE && self.registers[CONTROL_1] & DEN != 0 {
            self.badlines_allowed = true;
        }
    }

    fn badline_condition(&self) -> bool {
        self.badlines_allowed
            && (FIRST_BADLINE..=LAST_BADLINE).contains(&self.raster)
            && self.raster as u8 & 7 == self.registers[CONTROL_1] & 7
    }

    fn update_badline(&mut self) {
        self.check_display_enable();
        self.badline = self.badline_condition();
        if self.badline {
            self.display = true;
        }
    }

    fn update_counters(&mut self) {
        match self.cycle {
            14 => {
                self.vc = self.vc_base;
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
            _ => {}
        }
    }

    fn update_ba(&mut self) {
        let characters = self.badline && (12..=54).contains(&self.cycle);
        // Each sprite needs the bus from three cycles before its two cycles.
        let since_first = self.since(self.model.timing().sprite_cycle - 3);
        let sprites = since_first < 19
            && self
                .sprites
                .iter()
                .zip(0u8..)
                .any(|(sprite, n)| sprite.dma && (2 * n..2 * n + 5).contains(&since_first));
        self.ba_low = if characters || sprites {
            self.ba_low.saturating_add(1)
        } else {
            0
        };
    }

    fn collide(&mut self, sprites: u8, background: u8) {
        if sprites != 0 {
            if self.sprite_collisions == 0 {
                self.irq_flags |= IRQ_SPRITES;
            }
            self.sprite_collisions |= sprites;
        }
        if background != 0 {
            if self.background_collisions == 0 {
                self.irq_flags |= IRQ_BACKGROUND;
            }
            self.background_collisions |= background;
        }
    }
}
