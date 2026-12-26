//! The versions of the chip. Which one a machine has decides its timing.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum VicModel {
    /// PAL, in the original C64.
    Mos6569,
    /// PAL, in the C64C.
    Mos8565,
    /// NTSC, in the first few C64s.
    Mos6567R56A,
    /// NTSC, in the original C64.
    Mos6567R8,
    /// NTSC, in the C64C.
    Mos8562,
}

/// What differs between the television standards.
pub struct Timing {
    pub clock_hz: u32,
    /// The mains frequency, which drives the CIAs' time-of-day clocks.
    pub mains_hz: u32,
    pub cycles_per_line: u8,
    pub lines: u16,
    /// Raster line at the top of the picture we show, and its height.
    pub(super) frame_top: u16,
    pub frame_height: usize,
    /// Cycle in which sprite 0's data is read. The other sprites follow.
    pub(super) sprite_cycle: u8,
    /// Cycle that decides which sprites are shown on this line.
    pub(super) show_cycle: u8,
    /// Sprite coordinate of the first pixel in cycle 1, and the value after the highest one.
    first_x: u16,
    x_range: u16,
    /// In the middle of this cycle, the last four coordinates are repeated twice.
    repeating_cycle: u8,
}

static PAL: Timing = Timing {
    clock_hz: 985_248,
    mains_hz: 50,
    cycles_per_line: 63,
    lines: 312,
    frame_top: 16,
    frame_height: 272,
    sprite_cycle: 58,
    show_cycle: 58,
    first_x: 0x190,
    x_range: 0x1F8,
    repeating_cycle: u8::MAX,
};

static NTSC: Timing = Timing {
    clock_hz: 1_022_730,
    mains_hz: 60,
    cycles_per_line: 65,
    lines: 263,
    frame_top: 28,
    frame_height: 247,
    sprite_cycle: 59,
    show_cycle: 59,
    first_x: 0x198,
    x_range: 0x200,
    repeating_cycle: 62,
};

static EARLY_NTSC: Timing = Timing {
    cycles_per_line: 64,
    lines: 262,
    show_cycle: 58,
    repeating_cycle: u8::MAX,
    ..NTSC
};

impl VicModel {
    pub fn timing(self) -> &'static Timing {
        match self {
            VicModel::Mos6569 | VicModel::Mos8565 => &PAL,
            VicModel::Mos6567R8 | VicModel::Mos8562 => &NTSC,
            VicModel::Mos6567R56A => &EARLY_NTSC,
        }
    }

    /// Whether it belongs to the C64C's generation, which reacts to register changes differently.
    pub(super) fn is_new(self) -> bool {
        matches!(self, VicModel::Mos8565 | VicModel::Mos8562)
    }
}

impl Timing {
    /// X coordinate of a pixel, as sprites count it.
    pub(super) fn beam_x(&self, cycle: u8, pixel: u16) -> u16 {
        let halves = 2 * (cycle as u16 - 1) + pixel / 4;
        let repeating = 2 * (self.repeating_cycle as u16 - 1) + 1;
        let repeats = (halves + 1).saturating_sub(repeating).min(2);
        (self.first_x + 4 * (halves - repeats) + pixel % 4) % self.x_range
    }

    /// The line in which a picture ends. Pictures can go on after line 0.
    pub(super) fn frame_end(&self) -> u16 {
        (self.frame_top + self.frame_height as u16).saturating_sub(self.lines)
    }
}
