//! Turns fetched data into pixels. The chip's pixel pipeline takes more than a cycle, and
//! register changes reach different parts of it at different pixels.

use super::{
    BMM, CONTROL_1, CONTROL_2, CSEL, ECM, MCM, SPRITE_EXPAND_X, SPRITE_MULTICOLOR, SPRITE_PRIORITY,
    Vic, VicModel,
};
use crate::video::FRAME_WIDTH;
use serde::{Deserialize, Serialize};

/// First cycle inside the visible frame.
const FRAME_LEFT: u8 = 13;

/// Colours are 0-15, or this plus the number of the register ($D020-$D02E) that holds them.
const FROM_REGISTER: u8 = 0x20;
const BORDER: u8 = 0x20;
const BACKGROUND: u8 = 0x21;
const SPRITE_COLOR_1: u8 = 0x25;
const SPRITE_COLOR_2: u8 = 0x26;
const SPRITE_COLOR: u8 = 0x27;

const LIGHT_GREY: u8 = 15;

/// Eight pixels with the character code and colour that belong to them.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Cell {
    pattern: u8,
    char: u8,
    color: u8,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct SpriteShifter {
    /// Coordinate as latched by the pipeline.
    x: u16,
    shift: u32,
    pixel: u8,
    /// X expansion and multicolour flip-flops.
    expand_phase: bool,
    color_phase: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Pixels {
    /// Cells on their way to the shift register, and the one inside it.
    waiting: [Cell; 2],
    current: Cell,
    x_scroll: usize,
    /// Which half of a multicolour pixel comes next.
    color_phase: bool,
    pixel: u8,
    /// Mode bits as the pipeline sees them.
    mode_1: u8,
    /// On the newer chip: what they become in the next cycle.
    next_mode_1: u8,
    multicolor: bool,
    multicolor_shift: bool,

    sprites: [SpriteShifter; 8],
    /// One bit per sprite: waiting for its X coordinate, being drawn, held during data access.
    pending: u8,
    active: u8,
    halted: u8,
    priority: u8,
    sprite_multicolor: u8,
    expand_x: u8,

    border: bool,
    /// The colour registers one cycle ago.
    old_colors: [u8; 15],
    /// The colour register that was just written, counted from $D020.
    pub(super) written_color: Option<u8>,
}

impl Vic {
    /// Makes eight pixels. They belong to the previous cycle.
    pub(super) fn draw(&mut self) {
        let cycle = match self.cycle {
            1 => self.model.timing().cycles_per_line,
            cycle => cycle - 1,
        };
        let mut colors = [0; 8];
        let mut foreground = 0u8;
        self.draw_graphics(&mut colors, &mut foreground);
        self.draw_sprites(cycle, &mut colors, foreground);
        self.draw_border(&mut colors);
        self.output_pixels(cycle, colors);
    }

    fn draw_graphics(&mut self, colors: &mut [u8; 8], foreground: &mut u8) {
        let control_1 = self.registers[CONTROL_1] & (ECM | BMM);
        let multicolor = self.registers[CONTROL_2] & MCM != 0;
        let p = &mut self.pixels;
        let old_mode_1 = p.mode_1;
        let late = self.model.is_new();
        if late {
            p.mode_1 = std::mem::replace(&mut p.next_mode_1, control_1);
        }
        let changing = old_mode_1 != control_1
            || p.mode_1 != control_1
            || p.multicolor != multicolor
            || p.multicolor_shift != multicolor;
        if !changing && p.waiting[1].pattern == 0 && p.current.pattern == 0 && p.pixel == 0 {
            // Nothing but background, as in the borders. Only a new cell can change its colour.
            let before = p.graphics_color();
            colors[..p.x_scroll].fill(before);
            p.current = p.waiting[1];
            p.color_phase = p.x_scroll % 2 == 0;
            let after = p.graphics_color();
            colors[p.x_scroll..].fill(after);
            self.next_cell();
            return;
        }
        for (i, color) in colors.iter_mut().enumerate() {
            let p = &mut self.pixels;
            match i {
                _ if !changing => {}
                // The newer chip changes all bits of a register at once.
                4 if late => p.multicolor = multicolor,
                7 if late => {
                    p.color_phase &= p.multicolor_shift || !multicolor;
                    p.multicolor_shift = multicolor;
                }
                _ if late => {}
                // On the older chip mode bits turn on sooner than they turn off.
                4 => {
                    p.multicolor = multicolor || p.multicolor && p.mode_1 & ECM != 0;
                    p.mode_1 |= control_1;
                }
                5 => {
                    p.multicolor = multicolor;
                    if p.mode_1 & ECM != 0 {
                        p.mode_1 &= control_1 | ECM;
                    }
                }
                6 => p.mode_1 = control_1,
                7 if multicolor => {
                    // Pairs of bits count from the next pixel, wherever the cell started.
                    p.color_phase &= p.multicolor_shift;
                    p.multicolor_shift = true;
                }
                7 if p.mode_1 & ECM == 0 => p.multicolor_shift = false,
                0 => p.multicolor_shift &= p.multicolor,
                _ => {}
            }
            if i == p.x_scroll {
                p.current = p.waiting[1];
                p.color_phase = true;
            }
            let set = p.current.pattern & 0x80 != 0;
            if p.multicolor_shift && (p.mode_1 & BMM != 0 || p.current.color & 0x08 != 0) {
                if p.color_phase {
                    p.pixel = p.current.pattern >> 6;
                }
            } else {
                // While multicolour mode starts, this decides what a set pixel looks like.
                let plain = p.current.color & 0x08 == 0 && p.mode_1 & BMM == 0;
                p.pixel = match (set, plain) {
                    (false, _) => 0,
                    (true, false) => 2,
                    (true, true) => 3,
                };
            }
            p.current.pattern <<= 1;
            p.color_phase = !p.color_phase;

            *color = p.graphics_color();
            if p.pixel & 2 != 0 {
                *foreground |= 0x80 >> i;
            }
            if self.model == VicModel::Mos8565
                && i == 0
                && old_mode_1 & ECM != 0
                && (p.pixel & 2 == 0 || p.x_scroll != 0)
            {
                // This part of a change arrives one pixel later.
                let new = p.mode_1;
                p.mode_1 |= old_mode_1;
                *color = p.graphics_color();
                p.mode_1 = new;
            }
        }
        self.next_cell();
    }

    /// Moves the fetched cells one step towards the shift register.
    fn next_cell(&mut self) {
        // The fetch has already moved on to the next position.
        let index = self.buffer_index().wrapping_sub(1);
        let p = &mut self.pixels;
        p.waiting[1] = p.waiting[0];
        if (16..=55).contains(&self.cycle) && !self.vertical_border {
            p.waiting[0] = Cell {
                pattern: self.pattern,
                char: 0,
                color: 0,
            };
            if self.display {
                p.waiting[0].char = self.chars[index];
                p.waiting[0].color = self.colors[index];
            }
            p.x_scroll = self.registers[CONTROL_2] as usize & 7;
        } else {
            p.waiting[0].pattern = 0;
        }
    }

    fn draw_sprites(&mut self, cycle: u8, colors: &mut [u8; 8], foreground: u8) {
        let timing = self.model.timing();
        let x = [timing.beam_x(cycle, 0), timing.beam_x(cycle, 4)];
        // Which sprite, if any, had data read in the cycle being drawn.
        let first_cycle = timing.sprite_cycle;
        let slot = (cycle + timing.cycles_per_line - first_cycle) % timing.cycles_per_line;
        let sprite = if slot < 16 { 1u8 << (slot / 2) } else { 0 };
        let first = if slot.is_multiple_of(2) { sprite } else { 0 };
        let second = if slot % 2 == 1 { sprite } else { 0 };
        let p = &self.pixels;
        let idle = p.pending | p.active | p.halted | sprite | self.sprites_shown == 0
            && p.sprite_multicolor == self.registers[SPRITE_MULTICOLOR]
            && p.priority == self.registers[SPRITE_PRIORITY]
            && p.expand_x == self.registers[SPRITE_EXPAND_X];
        if idle {
            self.latch_sprite_x();
            return;
        }
        let mut collisions = (0, 0);
        let late = self.model.is_new();

        for (i, color) in colors.iter_mut().enumerate() {
            let p = &mut self.pixels;
            match i {
                2 if late => p.active &= !second,
                3 => p.halted |= first,
                4 => {
                    if !late {
                        p.active &= !second;
                    }
                    if cycle == first_cycle {
                        p.pending = self.sprites_shown;
                    }
                }
                6 => {
                    p.priority = self.registers[SPRITE_PRIORITY];
                    p.expand_x = self.registers[SPRITE_EXPAND_X];
                    if late {
                        let multicolor = self.registers[SPRITE_MULTICOLOR];
                        let toggled = multicolor ^ p.sprite_multicolor;
                        for (n, s) in p.sprites.iter_mut().enumerate() {
                            if toggled & 1 << n != 0 && !s.expand_phase {
                                s.color_phase = !(multicolor & 1 << n != 0 && s.color_phase);
                            }
                        }
                        p.sprite_multicolor = multicolor;
                    }
                }
                7 => {
                    if !late {
                        let multicolor = self.registers[SPRITE_MULTICOLOR];
                        let toggled = multicolor ^ p.sprite_multicolor;
                        for (n, s) in p.sprites.iter_mut().enumerate() {
                            if toggled & 1 << n != 0 {
                                s.color_phase = multicolor & 1 << n == 0;
                            }
                        }
                        p.sprite_multicolor = multicolor;
                    }
                    p.halted &= !second;
                    if second != 0 {
                        let n = second.trailing_zeros() as usize;
                        p.sprites[n].shift = self.sprites[n].data;
                    }
                }
                _ => {}
            }
            // On the newer chip a pair of bits is cut short if it starts just before the data access.
            let cut_short = if late && i == 2 { first } else { 0 };
            let visible = p.sprite_pixels(x[i / 4] + i as u16 % 4, cut_short);
            if visible == 0 {
                continue;
            }
            // Clearing a collision register takes until the middle of this cycle.
            let clearing = if i < 4 { self.collisions_cleared } else { 0 };
            if visible.count_ones() > 1 && clearing != 0x1E {
                collisions.0 |= visible;
            }
            let in_front = foreground & 0x80 >> i != 0;
            if in_front && clearing != 0x1F {
                collisions.1 |= visible;
            }
            let n = visible.trailing_zeros() as usize;
            if !(in_front && p.priority & 1 << n != 0) {
                *color = match p.sprites[n].pixel {
                    1 => SPRITE_COLOR_1,
                    2 => SPRITE_COLOR + n as u8,
                    _ => SPRITE_COLOR_2,
                };
            }
        }
        self.collide(collisions.0, collisions.1);
        self.latch_sprite_x();
    }

    fn latch_sprite_x(&mut self) {
        for (n, s) in self.pixels.sprites.iter_mut().enumerate() {
            let high = self.registers[0x10] as u16 >> n & 1;
            s.x = high << 8 | self.registers[n * 2] as u16;
        }
    }

    fn draw_border(&mut self, colors: &mut [u8; 8]) {
        let old = self.pixels.border;
        self.pixels.border = self.main_border;
        // With 38 columns the border changes one pixel before the end of the cycle.
        let split = if self.registers[CONTROL_2] & CSEL != 0 {
            8
        } else {
            7
        };
        if old {
            colors[..split].fill(BORDER);
        }
        if self.main_border {
            colors[split..].fill(BORDER);
        }
    }

    /// Looks up colour registers and stores the pixels. The first pixel still gets the colours of
    /// one cycle ago. On the newer chip, a register that was just written gives light grey there.
    fn output_pixels(&mut self, cycle: u8, mut pixels: [u8; 8]) {
        let mut current = [0; 15];
        current.copy_from_slice(&self.registers[0x20..0x2F]);
        let mut old = std::mem::replace(&mut self.pixels.old_colors, current);
        let written = self.pixels.written_color.take();
        if let (true, Some(register)) = (self.model.is_new(), written) {
            old[register as usize] = LIGHT_GREY;
        }

        let timing = self.model.timing();
        let row = if self.raster < timing.frame_end() {
            self.raster + timing.lines - timing.frame_top
        } else {
            self.raster.wrapping_sub(timing.frame_top)
        } as usize;
        let column = cycle.wrapping_sub(FRAME_LEFT) as usize * 8;
        if row >= timing.frame_height || column >= FRAME_WIDTH {
            return;
        }
        for (i, pixel) in pixels.iter_mut().enumerate() {
            if *pixel >= FROM_REGISTER {
                let colors = if i == 0 { &old } else { &current };
                *pixel = colors[(*pixel - FROM_REGISTER) as usize] & 0x0F;
            }
        }
        let start = row * FRAME_WIDTH + column;
        self.drawing[start..start + 8].copy_from_slice(&pixels);
    }
}

impl Pixels {
    fn graphics_color(&self) -> u8 {
        let Cell { char, color, .. } = self.current;
        let bitmap = self.mode_1 & BMM != 0;
        let extended = self.mode_1 & ECM != 0;
        match (extended, bitmap, self.multicolor, self.pixel) {
            (false, false, false, 0 | 1) => BACKGROUND,
            (false, false, false, _) => color,
            (false, false, true, 0) => BACKGROUND,
            (false, false, true, 1) => BACKGROUND + 1,
            (false, false, true, 2) => BACKGROUND + 2,
            (false, false, true, _) => color & 0x07,
            (false, true, false, 0 | 1) => char & 0x0F,
            (false, true, false, _) => char >> 4,
            (false, true, true, 0) => BACKGROUND,
            (false, true, true, 1) => char >> 4,
            (false, true, true, 2) => char & 0x0F,
            (false, true, true, _) => color,
            (true, false, false, 0 | 1) => BACKGROUND + (char >> 6),
            (true, false, false, _) => color,
            // The invalid modes are black, but still collide with sprites.
            _ => 0,
        }
    }

    /// Advances all sprites by one pixel. Returns those that aren't transparent.
    fn sprite_pixels(&mut self, x: u16, cut_short: u8) -> u8 {
        if self.pending | self.active == 0 {
            return 0;
        }
        let mut visible = 0;
        for (n, s) in self.sprites.iter_mut().enumerate() {
            let bit = 1 << n;
            if self.pending & !self.active & !self.halted & bit != 0 && s.x == x {
                self.active |= bit;
                s.expand_phase = true;
                s.color_phase = true;
            }
            if self.active & bit == 0 {
                continue;
            }
            if self.halted & bit == 0 {
                if s.expand_phase {
                    if self.sprite_multicolor & bit == 0 {
                        // On the newer chip a multicolour pixel ends before single ones begin.
                        if s.color_phase {
                            s.pixel = (s.shift >> 22) as u8 & 2;
                        }
                        s.color_phase = true;
                    } else {
                        if s.color_phase {
                            s.pixel = (s.shift >> 22) as u8 & 3;
                            if cut_short & bit != 0 {
                                s.pixel &= 2;
                            }
                        }
                        s.color_phase = !s.color_phase;
                    }
                    s.shift = s.shift << 1 & 0xFF_FFFF;
                }
                s.expand_phase = self.expand_x & bit == 0 || !s.expand_phase;
            }
            if s.pixel != 0 {
                visible |= bit;
            } else if s.shift == 0 {
                self.active &= !bit;
            }
        }
        visible
    }
}
