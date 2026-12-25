//! A voice's oscillator and waveform selector.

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

#[derive(Clone, Debug)]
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
        // Real chips connect the outputs of combined waveforms, and neighbouring bits then pull
        // each other down. This only approximates the result.
        match self.waveform & (TRIANGLE | SAWTOOTH | PULSE) {
            0 | PULSE => 0xFFF,
            TRIANGLE => triangle(),
            SAWTOOTH => position,
            3 => position & position << 1 & 0xFFF,
            5 => pull_down(triangle()),
            6 => pull_down(position),
            _ => pull_down(position & position << 1 & 0xFFF),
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

fn pull_down(value: u16) -> u16 {
    value & value << 1 & value >> 1 & 0xFFF
}

/// Whether the output still reaches the shift register when the test bit is cleared.
fn keeps_writing_back(old: u8, new: u8) -> bool {
    let swapped = matches!((old & 3, new & 3), (1, 2) | (2, 1));
    let excluded = new == NOISE || new == NOISE | PULSE || old == NOISE | PULSE;
    old > NOISE && !excluded && !swapped
}
