//! The analogue half of the SID: filter, volume and the C64's output stage. These are an average
//! 6581 and 8580, after the circuit analysis and measurements published by the reSID project.
//!
//! Signals are in volts from the operating point of the chip's amplifiers.

use super::SidModel;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::sync::LazyLock;

/// Cutoff frequency in Hz of the 6581 for some values of the 11-bit register. The jump at 1024 is
/// real: the chip's converter isn't monotonic.
/// The values are from reSID, Copyright (C) Dag Lem, GPL-2.0-or-later.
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

/// On the 8580 the frequency simply follows the register.
const CUTOFF_8580: &[(u16, f32)] = &[(0, 0.0), (2047, 12_500.0)];

/// The filter becomes unstable above this frequency.
const MAX_CUTOFF: f32 = 16_000.0;

/// Cutoff of the 6581 is set by a transistor. For small signals it is a resistor, whose conductance grows with
/// the control voltage above its threshold: by this many Hz for each volt.
const HZ_PER_VOLT: f32 = 7_800.0;
/// Cutoff register value where the control voltage reaches the threshold, and volts per step.
const THRESHOLD: f32 = 700.0;
const VOLTS_PER_STEP: f32 = 3.5 / 2047.0;

/// What the not quite ideal amplifiers add to the damping. An estimate.
const EXTRA_DAMPING: f32 = 0.2;
/// The amplifiers are linear up to the first voltage and can't go beyond the second. An estimate
/// from their 12 V supply.
const LINEAR_SWING: f32 = 2.5;
const MAX_SWING: f32 = 5.0;

/// Damping of the 8580 without resonance. Every four settings divide it by the square root of 2.
const FLAT_DAMPING_8580: f32 = std::f32::consts::SQRT_2;

/// Resistor values that the resonance and volume bits switch, lowest bit first.
const RESONANCE_RESISTORS: [f32; 4] = [7.0, 3.5, 2.0, 1.0];
const VOLUME_RESISTORS: [f32; 4] = [8.75, 4.25, 2.0, 1.0];

// The output stage passes about 16 Hz to 16 kHz.
const OUTPUT_LOW_PASS: f32 = 1e5;
const OUTPUT_HIGH_PASS: f32 = 100.0;

/// Range of one voice, and its level when silent, which the volume register scales too. That is
/// how programs play samples through it. The 8580 has hardly any, so they become very quiet.
const VOICE_SWING: f32 = 1.5;
const VOICE_LEVEL: f32 = VOICE_SWING / 2.0;
const MIXER_LEVEL: f32 = -VOICE_SWING / 18.0;
const VOICE_LEVEL_8580: f32 = VOICE_SWING / 60.0;
/// Waveform at which a voice is silent, as part of the full range.
const WAVE_ZERO: f32 = 0x380 as f32 / 4095.0;
const WAVE_ZERO_8580: f32 = 0x800 as f32 / 4095.0;
/// Loudest signal, for scaling to -1..1.
const FULL_SCALE: f32 = 3.0 * VOICE_SWING;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Mixer {
    model: SidModel,
    /// Seconds per clock cycle.
    period: f32,
    cutoff: u16,
    /// Cutoff as a step size per cycle for small signals, and the volts between the transistor's
    /// control voltage and its threshold.
    step: f32,
    margin: f32,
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

struct Converters {
    wave: Vec<f32>,
    envelope: Vec<f32>,
}

/// Each model's converters.
static CONVERTERS: LazyLock<[Converters; 2]> = LazyLock::new(|| {
    [SidModel::Mos6581, SidModel::Mos8580].map(|model| Converters {
        wave: converter_levels(12, model),
        envelope: converter_levels(8, model),
    })
});

impl Mixer {
    pub(super) fn new(model: SidModel, clock_hz: u32) -> Self {
        let mut mixer = Mixer {
            model,
            period: 1.0 / clock_hz as f32,
            cutoff: 0,
            step: 0.0,
            margin: 0.0,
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
        self.damping = match self.model {
            // A set bit takes its resistor out of the damping path.
            SidModel::Mos6581 => EXTRA_DAMPING + conductance(!value >> 4, RESONANCE_RESISTORS),
            SidModel::Mos8580 => FLAT_DAMPING_8580 * (-((value >> 4) as f32) / 8.0).exp2(),
        };
    }

    pub(super) fn write_mode(&mut self, value: u8) {
        self.mode = value >> 4;
        self.volume = conductance(value, VOLUME_RESISTORS) / conductance(0x0F, VOLUME_RESISTORS);
    }

    fn update_step(&mut self) {
        let table = match self.model {
            SidModel::Mos6581 => CUTOFF,
            SidModel::Mos8580 => CUTOFF_8580,
        };
        let i = table.partition_point(|&(x, _)| x <= self.cutoff).max(1) - 1;
        let (x0, y0) = table[i];
        let frequency = match table.get(i + 1) {
            Some(&(x1, y1)) => y0 + (y1 - y0) * (self.cutoff - x0) as f32 / (x1 - x0) as f32,
            None => y0,
        };
        self.step = TAU * frequency.min(MAX_CUTOFF) * self.period;
        self.margin = ((self.cutoff as f32 - THRESHOLD) * VOLTS_PER_STEP).abs();
    }

    /// Runs one cycle. Each voice has a 12-bit waveform and an 8-bit envelope.
    pub(super) fn tick(&mut self, voices: [(u16, u8); 3]) -> f32 {
        let converters = &CONVERTERS[self.model as usize];
        let (wave_zero, voice_level) = match self.model {
            SidModel::Mos6581 => (WAVE_ZERO, VOICE_LEVEL),
            SidModel::Mos8580 => (WAVE_ZERO_8580, VOICE_LEVEL_8580),
        };
        let (mut filtered, mut direct) = (0.0, 0.0);
        for (n, &(wave, envelope)) in voices.iter().enumerate() {
            let wave = converters.wave[wave as usize] - wave_zero;
            let signal = VOICE_SWING * wave * converters.envelope[envelope as usize] + voice_level;
            if self.routing & 1 << n != 0 {
                filtered += signal;
            } else if n != 2 || self.mode & 0x08 == 0 {
                direct += signal;
            }
        }

        self.band = limit(self.band - self.through_transistor(self.high));
        self.low = limit(self.low - self.through_transistor(self.band));
        self.high = limit(self.band * self.damping - self.low - filtered);
        for (bit, signal) in [(1, self.low), (2, self.band), (4, self.high)] {
            if self.mode & bit != 0 {
                direct -= signal;
            }
        }

        let mixed = (direct + MIXER_LEVEL) * self.volume / FULL_SCALE;
        self.output_low += OUTPUT_LOW_PASS * self.period * (mixed - self.output_low);
        self.output_high += OUTPUT_HIGH_PASS * self.period * (self.output_low - self.output_high);
        self.output_low - self.output_high
    }

    /// How far a signal moves the next stage in one cycle.
    ///
    /// On the 8580 this is an ordinary resistance. On the 6581, the transistor's gate gets the average of the control voltage and the signal, which cancels
    /// its curved response while the signal is small. A signal of more than twice the margin
    /// leaves that range at one end, and more current flows. This is why loud notes open the
    /// filter of a 6581, most of all at low cutoff frequencies.
    fn through_transistor(&self, signal: f32) -> f32 {
        if self.model == SidModel::Mos8580 {
            return self.step * signal;
        }
        let excess = (signal.abs() / 2.0 - self.margin).max(0.0);
        let extra = TAU * HZ_PER_VOLT * self.period / 2.0 * excess * excess;
        self.step * signal + extra.copysign(signal)
    }
}

/// An amplifier's output, which bends towards its limit.
fn limit(voltage: f32) -> f32 {
    let over = voltage.abs() - LINEAR_SWING;
    if over <= 0.0 {
        return voltage;
    }
    let room = MAX_SWING - LINEAR_SWING;
    (LINEAR_SWING + room * over / (room + over)).copysign(voltage)
}

/// Total conductance of the resistors whose bits are set.
fn conductance(bits: u8, resistors: [f32; 4]) -> f32 {
    (0..4)
        .filter(|bit| bits & 1 << bit != 0)
        .map(|bit| 1.0 / resistors[bit])
        .sum()
}

/// Output of a digital to analogue converter for every input, from 0 to 1. It is a ladder of
/// resistors R with a resistor 2R to each bit. On the 6581 these don't match well, and the one
/// that should end the ladder is missing, so the steps are uneven. The 8580 is as it should be.
fn converter_levels(bits: u32, model: SidModel) -> Vec<f32> {
    const BIT_RESISTOR: f64 = 2.2;
    if model == SidModel::Mos8580 {
        let highest = ((1u32 << bits) - 1) as f32;
        return (0..1u32 << bits)
            .map(|value| value as f32 / highest)
            .collect();
    }
    (0..1u32 << bits)
        .map(|value| {
            let bit = |n: u32| (value >> n & 1) as f64;
            let (mut voltage, mut resistance) = (bit(0), BIT_RESISTOR);
            for n in 1..bits {
                resistance += 1.0;
                let total = resistance + BIT_RESISTOR;
                voltage = (voltage * BIT_RESISTOR + bit(n) * resistance) / total;
                resistance = resistance * BIT_RESISTOR / total;
            }
            voltage as f32
        })
        .collect()
}
