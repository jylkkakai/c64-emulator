//! The analogue half of the SID: filter, volume and the C64's output stage. This follows the
//! simple linear model of early reSID versions, for an average 6581.

use crate::machine::CLOCK_HZ;
use std::f32::consts::TAU;

/// Cutoff frequency in Hz for some values of the 11-bit register. The jump at 1024 is real: the
/// chip's converter isn't monotonic.
const CUTOFF: &[(u16, f32)] = &[
    (0, 220.0),
    (128, 230.0),
    (256, 250.0),
    (384, 300.0),
    (512, 420.0),
    (640, 780.0),
    (768, 1600.0),
    (832, 2300.0),
    (896, 3200.0),
    (960, 4300.0),
    (992, 5000.0),
    (1008, 5400.0),
    (1016, 5700.0),
    (1023, 6000.0),
    (1024, 4600.0),
    (1032, 4800.0),
    (1056, 5300.0),
    (1088, 6000.0),
    (1120, 6600.0),
    (1152, 7200.0),
    (1280, 9500.0),
    (1408, 12000.0),
    (1536, 14500.0),
    (1664, 16000.0),
    (1792, 17100.0),
    (1920, 17700.0),
    (2047, 18000.0),
];

/// The filter becomes unstable above this frequency.
const MAX_CUTOFF: f32 = 16_000.0;

// The output stage passes about 16 Hz to 16 kHz.
const OUTPUT_LOW_PASS: f32 = 1e5 / CLOCK_HZ as f32;
const OUTPUT_HIGH_PASS: f32 = 100.0 / CLOCK_HZ as f32;

/// Waveform value at which a 6581 voice is silent, and the constant level each voice adds. The
/// volume register scales that level, which is how programs play samples through it.
const WAVE_ZERO: f32 = 0x380 as f32;
const VOICE_LEVEL: f32 = 0x800 as f32 * 255.0;
const MIXER_LEVEL: f32 = -(0xFFF as f32) * 255.0 / 18.0;
/// Loudest signal, for scaling to -1..1.
const FULL_SCALE: f32 = 4095.0 * 255.0 * 3.0;

#[derive(Clone, Debug)]
pub(super) struct Mixer {
    cutoff: u16,
    /// Cutoff as a step size per cycle, and damping.
    step: f32,
    damping: f32,
    /// Bit per voice that goes through the filter.
    routing: u8,
    /// Bits: low-pass, band-pass, high-pass, voice 3 off.
    mode: u8,
    volume: f32,

    high: f32,
    band: f32,
    low: f32,
    output_low: f32,
    output_high: f32,
}

impl Mixer {
    pub(super) fn new() -> Self {
        let mut mixer = Mixer {
            cutoff: 0,
            step: 0.0,
            damping: 0.0,
            routing: 0,
            mode: 0,
            volume: 0.0,
            high: 0.0,
            band: 0.0,
            low: 0.0,
            output_low: 0.0,
            output_high: 0.0,
        };
        mixer.update_step();
        mixer.write_resonance(0);
        mixer
    }

    pub(super) fn write_cutoff_low(&mut self, value: u8) {
        self.cutoff = self.cutoff & 0x7F8 | value as u16 & 7;
        self.update_step();
    }

    pub(super) fn write_cutoff_high(&mut self, value: u8) {
        self.cutoff = (value as u16) << 3 | self.cutoff & 7;
        self.update_step();
    }

    pub(super) fn write_resonance(&mut self, value: u8) {
        self.routing = value & 0x07;
        self.damping = 1.0 / (0.707 + (value >> 4) as f32 / 15.0);
    }

    pub(super) fn write_mode(&mut self, value: u8) {
        self.mode = value >> 4;
        self.volume = (value & 0x0F) as f32 / 15.0;
    }

    fn update_step(&mut self) {
        let i = CUTOFF.partition_point(|&(x, _)| x <= self.cutoff).max(1) - 1;
        let (x0, y0) = CUTOFF[i];
        let frequency = match CUTOFF.get(i + 1) {
            Some(&(x1, y1)) => y0 + (y1 - y0) * (self.cutoff - x0) as f32 / (x1 - x0) as f32,
            None => y0,
        };
        self.step = TAU * frequency.min(MAX_CUTOFF) / CLOCK_HZ as f32;
    }

    /// Runs one cycle. Each voice has a 12-bit waveform and an 8-bit envelope.
    pub(super) fn tick(&mut self, voices: [(u16, u8); 3]) -> f32 {
        let (mut filtered, mut direct) = (0.0, 0.0);
        for (n, &(wave, envelope)) in voices.iter().enumerate() {
            let signal = (wave as f32 - WAVE_ZERO) * envelope as f32 + VOICE_LEVEL;
            if self.routing & 1 << n != 0 {
                filtered += signal;
            } else if n != 2 || self.mode & 0x08 == 0 {
                direct += signal;
            }
        }

        self.band -= self.step * self.high;
        self.low -= self.step * self.band;
        self.high = self.band * self.damping - self.low - filtered;
        for (bit, signal) in [(1, self.low), (2, self.band), (4, self.high)] {
            if self.mode & bit != 0 {
                direct -= signal;
            }
        }

        let mixed = (direct + MIXER_LEVEL) * self.volume / FULL_SCALE;
        self.output_low += OUTPUT_LOW_PASS * (mixed - self.output_low);
        self.output_high += OUTPUT_HIGH_PASS * (self.output_low - self.output_high);
        self.output_low - self.output_high
    }
}
