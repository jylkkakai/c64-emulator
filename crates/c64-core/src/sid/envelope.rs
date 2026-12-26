//! A voice's envelope generator: attack, decay, sustain and release.
//!
//! The internal delays follow the published analysis of the chip in the reSID project. Programs
//! can see them through $D41C, and music depends on some of them, such as the "ADSR delay bug".

use serde::{Deserialize, Serialize};

/// Clock cycles per step, minus one, for each rate setting.
const RATE_PERIODS: [u16; 16] = [
    8, 31, 62, 94, 148, 219, 266, 312, 391, 976, 1953, 3125, 3906, 11719, 19531, 31250,
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum State {
    Attack,
    DecaySustain,
    Release,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Envelope {
    attack: usize,
    decay: usize,
    sustain: u8,
    release: usize,
    gate: bool,

    state: State,
    next_state: State,
    counter: u8,
    /// The counter as $D41C shows it, one cycle late.
    visible: u8,
    rate_counter: u16,
    rate_period: u16,
    rate_reached: bool,
    /// Divides the rate further as the level drops, which makes decay roughly exponential.
    divider: u8,
    divider_period: u8,
    /// The counter stops at zero until the next attack.
    hold_zero: bool,

    // Cycles left until a pending change happens; 0 if there is none.
    state_delay: u8,
    step_delay: u8,
    divider_delay: u8,
}

impl Envelope {
    pub(super) fn new() -> Self {
        Envelope {
            attack: 0,
            decay: 0,
            sustain: 0,
            release: 0,
            gate: false,
            state: State::Release,
            next_state: State::Release,
            counter: 0xAA,
            visible: 0,
            rate_counter: 0,
            rate_period: RATE_PERIODS[0],
            rate_reached: false,
            divider: 0,
            divider_period: 1,
            hold_zero: false,
            state_delay: 0,
            step_delay: 0,
            divider_delay: 0,
        }
    }

    pub(super) fn level(&self) -> u8 {
        self.counter
    }

    pub(super) fn visible(&self) -> u8 {
        self.visible
    }

    pub(super) fn write_gate(&mut self, gate: bool) {
        if gate == self.gate {
            return;
        }
        self.gate = gate;
        if gate {
            self.next_state = State::Attack;
            // The decay rate is in effect until the attack begins.
            self.state = State::DecaySustain;
            self.rate_period = RATE_PERIODS[self.decay];
            self.state_delay = 2;
            if self.rate_reached || self.divider_delay == 2 {
                let soon = self.divider_period == 1 || self.divider_delay == 2;
                self.step_delay = if soon { 2 } else { 4 };
            } else if self.divider_delay == 1 {
                self.state_delay = 3;
            }
        } else {
            self.next_state = State::Release;
            self.state_delay = if self.step_delay > 0 { 3 } else { 2 };
        }
    }

    pub(super) fn write_attack_decay(&mut self, value: u8) {
        self.attack = value as usize >> 4;
        self.decay = value as usize & 0x0F;
        match self.state {
            State::Attack => self.rate_period = RATE_PERIODS[self.attack],
            State::DecaySustain => self.rate_period = RATE_PERIODS[self.decay],
            State::Release => {}
        }
    }

    pub(super) fn write_sustain_release(&mut self, value: u8) {
        self.sustain = (value >> 4) * 0x11;
        self.release = value as usize & 0x0F;
        if self.state == State::Release {
            self.rate_period = RATE_PERIODS[self.release];
        }
    }

    pub(super) fn tick(&mut self) {
        self.visible = self.counter;
        if self.state_delay > 0 {
            self.state_delay -= 1;
            self.change_state();
        }
        if self.step_delay > 0 {
            self.step_delay -= 1;
            if self.step_delay == 0 {
                self.step();
            }
        }

        let mut divided = false;
        if self.divider_delay > 0 {
            self.divider_delay -= 1;
            divided = self.divider_delay == 0;
        }
        if divided {
            self.divider = 0;
            let falling = match self.state {
                State::Attack => false,
                State::DecaySustain => self.counter != self.sustain,
                State::Release => true,
            };
            if falling {
                self.step_delay = 1;
            }
        } else if self.rate_reached {
            self.rate_counter = 0;
            self.rate_reached = false;
            if self.state == State::Attack {
                self.divider = 0;
                self.step_delay = 2;
            } else if !self.hold_zero {
                self.divider += 1;
                if self.divider == self.divider_period {
                    self.divider_delay = if self.divider_period == 1 { 1 } else { 2 };
                }
            }
        }

        // The counter only stops when it equals the period. After a change to a shorter period
        // it may have to wrap around first: the ADSR delay bug.
        if self.rate_counter == self.rate_period {
            self.rate_reached = true;
        } else {
            self.rate_counter += 1;
            if self.rate_counter == 0x8000 {
                self.rate_counter = 1;
            }
        }
    }

    fn change_state(&mut self) {
        match self.next_state {
            State::Attack if self.state_delay == 0 => {
                self.state = State::Attack;
                self.rate_period = RATE_PERIODS[self.attack];
                self.hold_zero = false;
            }
            State::Release
                if self.state == State::Attack && self.state_delay == 0
                    || self.state == State::DecaySustain && self.state_delay == 1 =>
            {
                self.state = State::Release;
                self.rate_period = RATE_PERIODS[self.release];
            }
            _ => {}
        }
    }

    fn step(&mut self) {
        if self.hold_zero {
            return;
        }
        if self.state == State::Attack {
            self.counter = self.counter.wrapping_add(1);
            if self.counter == 0xFF {
                self.state = State::DecaySustain;
                self.rate_period = RATE_PERIODS[self.decay];
            }
        } else {
            self.counter = self.counter.wrapping_sub(1);
        }
        match self.counter {
            0xFF => self.divider_period = 1,
            0x5D => self.divider_period = 2,
            0x36 => self.divider_period = 4,
            0x1A => self.divider_period = 8,
            0x0E => self.divider_period = 16,
            0x06 => self.divider_period = 30,
            0x00 => {
                self.divider_period = 1;
                self.hold_zero = true;
            }
            _ => {}
        }
    }
}
