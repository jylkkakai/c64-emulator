//! A voice's oscillator and waveform selector.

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

/// Which shift register bits make up the top eight bits of the noise output, highest first.
const NOISE_BITS: [u8; 8] = [20, 18, 14, 11, 9, 5, 2, 0];

/// Cycles the test bit must be held before the shift register starts filling with ones, and
/// between the steps after that. It depends on the chip and its temperature.
const NOISE_FADE_START: u32 = 35_000;
const NOISE_FADE_STEP: u32 = 1_000;
/// Likewise for the output when no waveform is selected.
const OUTPUT_FADE_START: u32 = 182_000;
const OUTPUT_FADE_STEP: u32 = 1_500;

/// Combined waveforms connect the outputs of several selectors, so bits that are 0 pull down their
/// neighbours. A bit stays 1 while the pulls on it add up to less than its strength.
///
/// The values were fitted to recordings of $D41B from a real 6581, which come with the reSID test
/// programs. The model gives the recorded value 99% of the time or more; other chips vary.
struct Pull {
    /// By distance from the bit, starting with its direct neighbour.
    from_below: [f32; 11],
    from_above: [f32; 11],
    /// Of the top eight bits, lowest first. The others can't be read, and are taken to be like
    /// the lowest of these.
    strength: [f32; 8],
}

const PULLS: [Pull; 4] = [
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

/// The result of each of [`PULLS`] for every input.
static COMBINED: LazyLock<[Vec<u16>; 4]> =
    LazyLock::new(|| PULLS.map(|pull| (0..0x1000).map(|input| pull.apply(input)).collect()));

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
    output: u16,
    output_fade: u32,
}

impl Oscillator {
    pub(super) fn new() -> Self {
        Oscillator {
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
            output: 0,
            output_fade: 0,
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
            self.noise_fade = NOISE_FADE_START;
        } else if value & TEST == 0 && before & TEST != 0 {
            if keeps_writing_back(old_waveform, self.waveform) {
                self.write_back_noise();
            }
            self.shift_noise(!self.noise >> 17 & 1);
        }
        if self.waveform == 0 && old_waveform != 0 {
            self.output_fade = OUTPUT_FADE_START;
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
                        self.noise_fade = NOISE_FADE_STEP;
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
                        self.output_fade = OUTPUT_FADE_STEP;
                    }
                }
            }
        } else {
            let mut output = self.triangle_sawtooth(position, source_top_bit);
            if self.waveform & PULSE != 0 && !self.pulse_high {
                output = 0;
            }
            if self.waveform & NOISE != 0 {
                output &= self.noise_output();
            }
            self.output = output;

            if self.waveform & SAWTOOTH != 0 && self.waveform != SAWTOOTH && output & 0x800 == 0 {
                // A combined waveform can pull down the oscillator's own top bit.
                self.accumulator &= 0x7F_FFFF;
            }
            if self.waveform > NOISE && self.control & TEST == 0 && self.noise_delay != 1 {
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
        match self.waveform & (TRIANGLE | SAWTOOTH | PULSE) {
            0 | PULSE => 0xFFF,
            TRIANGLE => triangle(),
            SAWTOOTH => position,
            // The triangle has no lowest bit that could pull.
            5 => COMBINED[2][triangle() as usize | 1],
            6 => COMBINED[1][position as usize],
            3 => COMBINED[0][(position & triangle()) as usize],
            _ => COMBINED[3][(position & triangle()) as usize],
        }
    }

    fn noise_output(&self) -> u16 {
        NOISE_BITS
            .iter()
            .fold(0, |sum, &bit| sum << 1 | (self.noise >> bit & 1) as u16)
            << 4
    }

    fn shift_noise(&mut self, bit: u32) {
        self.noise = (self.noise << 1 | bit) & 0x7F_FFFF;
    }

    /// Noise combined with another waveform clears bits in the shift register.
    fn write_back_noise(&mut self) {
        for (i, &bit) in NOISE_BITS.iter().enumerate() {
            if self.output & 0x800 >> i == 0 {
                self.noise &= !(1 << bit);
            }
        }
    }
}

/// Whether the output still reaches the shift register when the test bit is cleared.
fn keeps_writing_back(old: u8, new: u8) -> bool {
    let swapped = matches!((old & 3, new & 3), (1, 2) | (2, 1));
    let excluded = new == NOISE || new == NOISE | PULSE || old == NOISE | PULSE;
    old > NOISE && !excluded && !swapped
}
