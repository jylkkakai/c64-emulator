//! A voice's oscillator and waveform selector.

use super::SidModel;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

const TEST: u8 = 0x08;
const RING: u8 = 0x04;
const SYNC: u8 = 0x02;

// Waveform bits, after shifting the control register down.
const TRIANGLE: u8 = 1;
const SAWTOOTH: u8 = 2;
const PULSE: u8 = 4;
const NOISE: u8 = 8;
const NOISE_PULSE: u8 = NOISE | PULSE;

/// Which shift register bits make up the top eight bits of the noise output, highest first.
const NOISE_BITS: [u8; 8] = [20, 18, 14, 11, 9, 5, 2, 0];

/// Cycles until something starts to change, and between the steps after that. They depend on the
/// chip and its temperature.
struct Fade {
    start: u32,
    step: u32,
}

impl SidModel {
    /// How the shift register fills with ones while the test bit is held.
    fn noise_fade(self) -> Fade {
        match self {
            SidModel::Mos6581 => Fade {
                start: 35_000,
                step: 1_000,
            },
            SidModel::Mos8580 => Fade {
                start: 2_520_000,
                step: 315_000,
            },
        }
    }

    /// How the output leaks away when no waveform is selected.
    fn output_fade(self) -> Fade {
        match self {
            SidModel::Mos6581 => Fade {
                start: 182_000,
                step: 1_500,
            },
            SidModel::Mos8580 => Fade {
                start: 4_400_000,
                step: 50_000,
            },
        }
    }

    fn combined(self) -> &'static [Vec<u16>; 4] {
        match self {
            SidModel::Mos6581 => &COMBINED_6581,
            SidModel::Mos8580 => &COMBINED_8580,
        }
    }
}

/// Combined waveforms connect the outputs of several selectors, so bits that are 0 pull down their
/// neighbours. A bit stays 1 while the pulls on it add up to less than its strength.
///
/// The values were fitted to recordings of $D41B from a real 6581 and 8580, which come with the
/// reSID test programs. The model gives the recorded value 99% of the time or more for the 6581,
/// and 90 to 98% for the 8580. Other chips vary.
struct Pull {
    /// By distance from the bit, starting with its direct neighbour.
    from_below: [f32; 11],
    from_above: [f32; 11],
    /// Of the top eight bits, lowest first. The others can't be read, and are taken to be like
    /// the lowest of these.
    strength: [f32; 8],
}

const PULLS_6581: [Pull; 4] = [
    // Triangle and sawtooth.
    Pull {
        from_below: [8.61, 3.83, 4.46, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        from_above: [8.39, 4.08, 3.71, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        strength: [9.38, 9.91, 9.96, 10.0, 9.83, 6.25, 0.0, 0.0],
    },
    // Sawtooth and pulse.
    Pull {
        from_below: [3.1, 3.1, 3.1, 2.94, 2.72, 2.58, 2.25, 2.16, 1.9, 1.87, 0.0],
        from_above: [3.23, 3.01, 2.97, 2.1, 2.16, 1.86, 0.0, 0.0, 0.0, 0.0, 0.0],
        strength: [6.5, 8.49, 8.87, 9.65, 10.0, 9.99, 9.72, 0.0],
    },
    // Triangle and pulse.
    Pull {
        from_below: [
            4.51, 3.98, 3.61, 3.1, 2.79, 2.49, 2.2, 1.96, 1.78, 1.59, 0.0,
        ],
        from_above: [5.02, 4.81, 4.5, 4.42, 4.21, 3.8, 2.2, 0.0, 0.0, 0.0, 0.0],
        strength: [9.11, 9.98, 9.94, 9.93, 9.54, 9.95, 9.57, 10.0],
    },
    // All three.
    Pull {
        from_below: [3.1, 3.64, 4.18, 2.49, 3.0, 3.57, 1.14, 2.46, 0.45, 0.0, 0.0],
        from_above: [5.11, 3.98, 2.74, 2.07, 3.1, 1.04, 0.0, 0.0, 0.0, 0.0, 0.0],
        strength: [2.84, 6.54, 10.0, 7.4, 7.42, 7.86, 6.5, 0.0],
    },
];

const PULLS_8580: [Pull; 4] = [
    Pull {
        from_below: [
            10.0, 5.32, 0.91, 0.67, 0.22, 0.22, 0.22, 0.08, 0.0, 0.0, 0.0,
        ],
        from_above: [7.21, 6.41, 4.88, 0.76, 0.42, 0.16, 0.0, 0.0, 0.0, 0.0, 0.0],
        strength: [6.1, 6.64, 6.78, 6.98, 7.13, 7.25, 4.7, 3.82],
    },
    Pull {
        from_below: [
            4.72, 2.92, 2.27, 1.38, 1.19, 0.9, 0.67, 0.56, 0.47, 0.36, 0.28,
        ],
        from_above: [5.48, 4.62, 3.94, 3.31, 2.74, 2.16, 1.65, 0.0, 0.0, 0.0, 0.0],
        strength: [9.81, 9.79, 10.0, 9.93, 9.76, 9.77, 9.9, 9.36],
    },
    Pull {
        from_below: [
            4.55, 2.99, 2.15, 1.43, 1.02, 0.76, 0.55, 0.42, 0.27, 0.17, 0.21,
        ],
        from_above: [5.72, 5.17, 4.56, 4.09, 3.69, 3.37, 2.8, 0.0, 0.0, 0.0, 0.0],
        strength: [8.79, 9.25, 9.77, 10.0, 9.81, 9.91, 9.95, 9.27],
    },
    Pull {
        from_below: [
            10.0, 6.78, 3.42, 2.18, 1.38, 1.16, 0.67, 0.43, 0.34, 0.21, 0.08,
        ],
        from_above: [7.62, 6.78, 5.85, 5.1, 4.11, 2.92, 2.56, 0.0, 0.0, 0.0, 0.0],
        strength: [5.99, 6.8, 7.71, 8.19, 8.42, 8.73, 8.83, 7.07],
    },
];

/// The result of each pull for every input.
static COMBINED_6581: LazyLock<[Vec<u16>; 4]> = LazyLock::new(|| combine(PULLS_6581));
static COMBINED_8580: LazyLock<[Vec<u16>; 4]> = LazyLock::new(|| combine(PULLS_8580));

fn combine(pulls: [Pull; 4]) -> [Vec<u16>; 4] {
    pulls.map(|pull| (0..0x1000).map(|input| pull.apply(input)).collect())
}

impl Pull {
    fn apply(&self, input: u16) -> u16 {
        let is_low = |bit: usize| input & 1 << bit == 0;
        (0..12)
            .filter(|&bit| !is_low(bit))
            .filter(|&bit| {
                let below = (0..bit)
                    .filter(|&n| is_low(n))
                    .map(|n| self.from_below[bit - n - 1]);
                let above = (bit + 1..12)
                    .filter(|&n| is_low(n))
                    .map(|n| self.from_above[n - bit - 1]);
                below.chain(above).sum::<f32>() < self.strength[bit.saturating_sub(4)]
            })
            .fold(0, |output, bit| output | 1 << bit)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Oscillator {
    model: SidModel,
    pub(super) frequency: u16,
    pub(super) pulse_width: u16,
    control: u8,
    waveform: u8,

    /// 24 bits.
    accumulator: u32,
    top_bit_rose: bool,
    /// 23 bits.
    noise: u32,
    /// Cycles until the noise register shifts, or 0.
    noise_delay: u8,
    noise_fade: u32,
    pulse_high: bool,
    /// The selected waveforms, and what leaves the chip.
    selected: u16,
    output: u16,
    output_fade: u32,
    /// Triangle and sawtooth take a cycle longer on the 8580.
    late: u16,
}

impl Oscillator {
    pub(super) fn new(model: SidModel) -> Self {
        Oscillator {
            model,
            frequency: 0,
            pulse_width: 0,
            control: 0,
            waveform: 0,
            accumulator: 0x55_5555,
            top_bit_rose: false,
            noise: 0x7F_FFFE,
            noise_delay: 0,
            noise_fade: 0,
            pulse_high: true,
            selected: 0,
            output: 0,
            output_fade: 0,
            late: 0,
        }
    }

    /// The 12-bit waveform.
    pub(super) fn output(&self) -> u16 {
        self.output
    }

    pub(super) fn write_control(&mut self, value: u8) {
        let before = std::mem::replace(&mut self.control, value);
        let old_waveform = std::mem::replace(&mut self.waveform, value >> 4);
        if value & TEST != 0 && before & TEST == 0 {
            self.accumulator = 0;
            self.noise_delay = 0;
            self.noise_fade = self.model.noise_fade().start;
        } else if value & TEST == 0 && before & TEST != 0 {
            if self.keeps_writing_back(old_waveform) {
                self.write_back_noise();
            }
            self.shift_noise(!self.noise >> 17 & 1);
        }
        if self.waveform == 0 && old_waveform != 0 {
            self.output_fade = self.model.output_fade().start;
        }
    }

    pub(super) fn tick(&mut self) {
        if self.control & TEST != 0 {
            self.top_bit_rose = false;
            self.pulse_high = true;
            if self.noise_fade > 0 {
                self.noise_fade -= 1;
                if self.noise_fade == 0 {
                    self.noise |= (self.noise << 1 | 1) & 0x7F_FFFF;
                    if self.noise != 0x7F_FFFF {
                        self.noise_fade = self.model.noise_fade().step;
                    }
                }
            }
            return;
        }
        let next = (self.accumulator + self.frequency as u32) & 0xFF_FFFF;
        let rose = !self.accumulator & next;
        self.accumulator = next;
        self.top_bit_rose = rose & 0x80_0000 != 0;
        if rose & 0x08_0000 != 0 {
            self.noise_delay = 2;
        } else if self.noise_delay > 0 {
            self.noise_delay -= 1;
            if self.noise_delay == 0 {
                self.shift_noise((self.noise >> 22 ^ self.noise >> 17) & 1);
            }
        }
    }

    pub(super) fn top_bit(&self) -> bool {
        self.accumulator & 0x80_0000 != 0
    }

    pub(super) fn is_synced_by(&self, source: &Oscillator, source_of_source: &Oscillator) -> bool {
        let source_is_reset = source.control & SYNC != 0 && source_of_source.top_bit_rose;
        self.control & SYNC != 0 && source.top_bit_rose && !source_is_reset
    }

    pub(super) fn restart(&mut self) {
        self.accumulator = 0;
    }

    /// Works out the output. `source_top_bit` belongs to the voice used for ring modulation.
    pub(super) fn update_output(&mut self, source_top_bit: bool) {
        let position = (self.accumulator >> 12) as u16;
        if self.waveform == 0 {
            // The last value stays, and slowly leaks away.
            if self.output_fade > 0 {
                self.output_fade -= 1;
                if self.output_fade == 0 {
                    self.output &= self.output >> 1;
                    if self.output != 0 {
                        self.output_fade = self.model.output_fade().step;
                    }
                }
            }
        } else {
            let current = self.triangle_sawtooth(position, source_top_bit);
            let mut others = 0xFFF;
            if self.waveform & PULSE != 0 && !self.pulse_high {
                others = 0;
            }
            if self.waveform & NOISE != 0 {
                others &= self.noise_output();
            }
            if self.waveform == NOISE_PULSE {
                others = self.noise_pulse(others);
            }
            self.selected = current & others;
            self.output = self.selected;
            if self.model == SidModel::Mos8580 {
                if self.waveform & (TRIANGLE | SAWTOOTH) != 0 {
                    self.output = std::mem::replace(&mut self.late, current) & others;
                }
            } else if self.waveform & SAWTOOTH != 0
                && self.waveform != SAWTOOTH
                && self.selected & 0x800 == 0
            {
                // A combined waveform can pull down the oscillator's own top bit.
                self.accumulator &= 0x7F_FFFF;
            }
            let allowed = match (self.model, self.waveform) {
                // The pulse alone is too weak while the register rests.
                (SidModel::Mos6581, NOISE_PULSE) => self.noise_delay > 1,
                _ => self.waveform > NOISE && self.noise_delay != 1,
            };
            if allowed && self.control & TEST == 0 {
                self.write_back_noise();
            }
        }
        // The comparison takes effect one cycle later.
        self.pulse_high = self.control & TEST != 0 || position >= self.pulse_width;
    }

    fn triangle_sawtooth(&self, position: u16, source_top_bit: bool) -> u16 {
        let triangle = || {
            let ring = self.control & RING != 0 && !source_top_bit;
            let falling = (position & 0x800 != 0) ^ ring;
            (if falling { !position } else { position }) << 1 & 0xFFF
        };
        let combined = self.model.combined();
        match self.waveform & (TRIANGLE | SAWTOOTH | PULSE) {
            0 | PULSE => 0xFFF,
            TRIANGLE => triangle(),
            SAWTOOTH => position,
            // The triangle has no lowest bit that could pull.
            5 => combined[2][triangle() as usize | 1],
            6 => combined[1][position as usize],
            // Recordings of the 8580 have bits that are 0 in the triangle.
            both if self.model == SidModel::Mos8580 => {
                combined[if both == 3 { 0 } else { 3 }][position as usize]
            }
            3 => combined[0][(position & triangle()) as usize],
            _ => combined[3][(position & triangle()) as usize],
        }
    }

    fn noise_output(&self) -> u16 {
        NOISE_BITS
            .iter()
            .fold(0, |sum, &bit| sum << 1 | (self.noise >> bit & 1) as u16)
            << 4
    }

    /// Noise and pulse also pull down each other's bits.
    fn noise_pulse(&self, noise: u16) -> u16 {
        match self.model {
            SidModel::Mos6581 if noise < 0xF00 => 0,
            SidModel::Mos6581 => noise & noise << 1 & noise << 2,
            SidModel::Mos8580 if noise < 0xFC0 => noise & noise << 1,
            SidModel::Mos8580 => 0xFC0,
        }
    }

    fn shift_noise(&mut self, bit: u32) {
        self.noise = (self.noise << 1 | bit) & 0x7F_FFFF;
    }

    /// Noise combined with another waveform clears bits in the shift register.
    fn write_back_noise(&mut self) {
        for (i, &bit) in NOISE_BITS.iter().enumerate() {
            if self.selected & 0x800 >> i == 0 {
                self.noise &= !(1 << bit);
            }
        }
    }

    /// Whether the output still reaches the shift register when the test bit is cleared.
    fn keeps_writing_back(&self, old: u8) -> bool {
        let new = self.waveform;
        old > NOISE
            && match self.model {
                SidModel::Mos6581 => {
                    let swapped = matches!((old & 3, new & 3), (1, 2) | (2, 1));
                    !matches!(new, NOISE | NOISE_PULSE) && old != NOISE_PULSE && !swapped
                }
                SidModel::Mos8580 if new == NOISE => old & 3 == 3,
                SidModel::Mos8580 => old != NOISE_PULSE || matches!(new, 0x9 | 0xE),
            }
    }
}
