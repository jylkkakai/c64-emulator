//! The SID sound chip.

mod envelope;
mod mixer;
mod oscillator;
mod resampler;
#[cfg(test)]
mod tests;

use crate::pots::DISCONNECTED;
use envelope::Envelope;
use mixer::Mixer;
use oscillator::Oscillator;
use resampler::Resampler;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum SidModel {
    /// In the original C64.
    Mos6581,
    /// In the C64C.
    Mos8580,
}

impl SidModel {
    /// Cycles until the last value on the chip's data bus has leaked away.
    fn bus_decay(self) -> u32 {
        match self {
            SidModel::Mos6581 => 0x1D00,
            SidModel::Mos8580 => 0xA2000,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sid {
    model: SidModel,
    clock_hz: u32,
    oscillators: [Oscillator; 3],
    envelopes: [Envelope; 3],
    mixer: Mixer,
    /// Without one, the analogue half is skipped to save time.
    #[serde(skip)]
    resampler: Option<Resampler>,
    /// Reading a write-only register returns the last value transferred.
    bus: u8,
    bus_decay: u32,
    /// Last measurement of the paddle inputs.
    pots: [u8; 2],
}

impl Sid {
    pub(crate) fn new(model: SidModel, clock_hz: u32) -> Self {
        Sid {
            model,
            clock_hz,
            oscillators: std::array::from_fn(|_| Oscillator::new(model)),
            envelopes: std::array::from_fn(|_| Envelope::new()),
            mixer: Mixer::new(model, clock_hz),
            resampler: None,
            bus: 0,
            bus_decay: 0,
            pots: [DISCONNECTED; 2],
        }
    }

    /// The RESET line: everything starts over, except that sound stays on.
    pub(crate) fn reset(&mut self) {
        let resampler = self.resampler.take();
        *self = Sid {
            resampler,
            ..Sid::new(self.model, self.clock_hz)
        };
    }

    /// Keeps the sound output of the chip it replaces.
    pub(crate) fn take_output(&mut self, old: &mut Sid) {
        self.resampler = old.resampler.take();
    }

    /// Starts making sound, or changes the sample rate slightly while keeping what was made.
    pub fn set_sample_rate(&mut self, rate: f64) {
        match &mut self.resampler {
            Some(resampler) => resampler.set_rate(rate, self.clock_hz),
            None => self.resampler = Some(Resampler::new(rate, self.clock_hz)),
        }
    }

    /// Takes the samples made since the last call, between -1 and 1.
    pub fn take_samples(&mut self) -> Vec<f32> {
        self.resampler
            .as_mut()
            .map(|resampler| std::mem::take(&mut resampler.samples))
            .unwrap_or_default()
    }

    pub(crate) fn tick(&mut self) {
        for envelope in &mut self.envelopes {
            envelope.tick();
        }
        for oscillator in &mut self.oscillators {
            oscillator.tick();
        }
        // Each voice is synchronised to, and ring modulated by, the one before it.
        let o = &self.oscillators;
        let restart: [bool; 3] =
            std::array::from_fn(|n| o[n].is_synced_by(&o[(n + 2) % 3], &o[(n + 1) % 3]));
        for (oscillator, restart) in self.oscillators.iter_mut().zip(restart) {
            if restart {
                oscillator.restart();
            }
        }
        for n in 0..3 {
            let source_top_bit = self.oscillators[(n + 2) % 3].top_bit();
            self.oscillators[n].update_output(source_top_bit);
        }

        if self.bus_decay > 0 {
            self.bus_decay -= 1;
            if self.bus_decay == 0 {
                self.bus = 0;
            }
        }
        if let Some(resampler) = &mut self.resampler {
            let voices =
                std::array::from_fn(|n| (self.oscillators[n].output(), self.envelopes[n].level()));
            resampler.push(self.mixer.tick(voices));
        }
    }

    /// The end of a measurement of the paddle inputs, which takes 512 cycles.
    pub(crate) fn set_pots(&mut self, values: [u8; 2]) {
        self.pots = values;
    }

    pub(crate) fn read(&mut self, register: u8) -> u8 {
        self.bus = match register & 0x1F {
            0x19 => self.pots[0],
            0x1A => self.pots[1],
            0x1B => (self.oscillators[2].output() >> 4) as u8,
            0x1C => self.envelopes[2].visible(),
            _ => return self.bus,
        };
        self.bus_decay = self.model.bus_decay();
        self.bus
    }

    pub(crate) fn write(&mut self, register: u8, value: u8) {
        self.bus = value;
        self.bus_decay = self.model.bus_decay();
        let register = register & 0x1F;
        match register {
            0x00..=0x14 => {
                let n = register as usize / 7;
                let (oscillator, envelope) = (&mut self.oscillators[n], &mut self.envelopes[n]);
                let (wide, value16) = (value as u16, (value as u16) << 8);
                match register % 7 {
                    0 => oscillator.frequency = oscillator.frequency & 0xFF00 | wide,
                    1 => oscillator.frequency = value16 | oscillator.frequency & 0xFF,
                    2 => oscillator.pulse_width = oscillator.pulse_width & 0xF00 | wide,
                    3 => {
                        oscillator.pulse_width = value16 & 0xF00 | oscillator.pulse_width & 0xFF;
                    }
                    4 => {
                        oscillator.write_control(value);
                        envelope.write_gate(value & 1 != 0);
                    }
                    5 => envelope.write_attack_decay(value),
                    _ => envelope.write_sustain_release(value),
                }
            }
            0x15 => self.mixer.write_cutoff_low(value),
            0x16 => self.mixer.write_cutoff_high(value),
            0x17 => self.mixer.write_resonance(value),
            0x18 => self.mixer.write_mode(value),
            _ => {}
        }
    }
}
