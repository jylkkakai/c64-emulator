//! MOS 6526 Complex Interface Adapter: ports, timers, time-of-day clock and serial register.
//!
//! The timer pipeline follows Wolfgang Lorenz's "A Software Model of the CIA6526": signals
//! that take several cycles to act travel through `delay`, moving one bit per cycle, and
//! `feed` holds the bits that enter it on every cycle.

const COUNT_A: [u32; 4] = [1 << 0, 1 << 1, 1 << 2, 1 << 3];
const COUNT_B: [u32; 4] = [1 << 4, 1 << 5, 1 << 6, 1 << 7];
const LOAD_A: [u32; 3] = [1 << 8, 1 << 9, 1 << 20];
const LOAD_B: [u32; 3] = [1 << 10, 1 << 11, 1 << 21];
const PULSE_A: [u32; 2] = [1 << 12, 1 << 13];
const PULSE_B: [u32; 2] = [1 << 14, 1 << 15];
const INTERRUPT: [u32; 2] = [1 << 16, 1 << 17];
const ONE_SHOT_A: u32 = 1 << 18;
const ONE_SHOT_B: u32 = 1 << 19;

/// First stages, which nothing shifts into.
const FIRST_STAGES: u32 =
    COUNT_A[0] | COUNT_B[0] | LOAD_A[0] | LOAD_B[0] | PULSE_A[0] | PULSE_B[0] | INTERRUPT[0];
const PIPELINE: u32 = (1 << 18) - 1;

pub const ICR_TIMER_A: u8 = 0x01;
pub const ICR_TIMER_B: u8 = 0x02;
pub const ICR_ALARM: u8 = 0x04;
pub const ICR_SERIAL: u8 = 0x08;
pub const ICR_FLAG: u8 = 0x10;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CiaModel {
    /// The original chip, which raises interrupts one cycle late.
    #[default]
    Mos6526,
    /// The later 6526A / 8521.
    Mos6526A,
}

#[derive(Clone, Copy, Debug, Default)]
struct Timer {
    counter: u16,
    latch: u16,
    control: u8,
    /// Output flip-flop for toggle mode.
    toggle: bool,
    /// Output level for pulse mode.
    pulse: bool,
}

impl Timer {
    const START: u8 = 0x01;
    const PORT_B: u8 = 0x02;
    const TOGGLE: u8 = 0x04;
    const ONE_SHOT: u8 = 0x08;
    const LOAD: u8 = 0x10;

    fn output(&self) -> bool {
        if self.control & Self::TOGGLE != 0 {
            self.toggle
        } else {
            self.pulse
        }
    }
}

#[derive(Clone, Debug)]
pub struct Cia {
    model: CiaModel,
    port_a: u8,
    port_b: u8,
    ddr_a: u8,
    ddr_b: u8,
    timer_a: Timer,
    timer_b: Timer,
    delay: u32,
    feed: u32,
    icr: u8,
    mask: u8,
    irq: bool,
    tod: Tod,
    serial_data: u8,
    serial_pending: bool,
    /// Timer A underflows left until the current byte is shifted out.
    serial_count: u8,
}

impl Cia {
    /// `tod_period` is the number of clock cycles per mains cycle on the TOD pin.
    pub fn new(model: CiaModel, tod_period: u32) -> Self {
        let timer = Timer {
            counter: 0xFFFF,
            latch: 0xFFFF,
            ..Timer::default()
        };
        Cia {
            model,
            port_a: 0,
            port_b: 0,
            ddr_a: 0,
            ddr_b: 0,
            timer_a: timer,
            timer_b: timer,
            delay: 0,
            feed: 0,
            icr: 0,
            mask: 0,
            irq: false,
            tod: Tod::new(tod_period),
            serial_data: 0,
            serial_pending: false,
            serial_count: 0,
        }
    }

    /// True while the interrupt output is active.
    pub fn irq(&self) -> bool {
        self.irq
    }

    /// Levels the chip drives on port A. Input pins read as 1, because of the pull-ups.
    pub fn output_a(&self) -> u8 {
        self.port_a | !self.ddr_a
    }

    /// Levels the chip drives on port B, including the timer outputs on bits 6 and 7.
    pub fn output_b(&self) -> u8 {
        let mut value = self.port_b | !self.ddr_b;
        for (timer, bit) in [(&self.timer_a, 0x40), (&self.timer_b, 0x80)] {
            if timer.control & Timer::PORT_B != 0 {
                value = if timer.output() {
                    value | bit
                } else {
                    value & !bit
                };
            }
        }
        value
    }

    /// Signals a falling edge on the FLAG pin.
    pub fn trigger_flag(&mut self) {
        self.raise(ICR_FLAG);
    }

    /// Reads a register. `lines_a` and `lines_b` are the actual levels on the port pins.
    pub fn read(&mut self, register: u8, lines_a: u8, lines_b: u8) -> u8 {
        match register & 0x0F {
            0x0 => lines_a,
            0x1 => lines_b,
            0x2 => self.ddr_a,
            0x3 => self.ddr_b,
            0x4 => self.timer_a.counter as u8,
            0x5 => (self.timer_a.counter >> 8) as u8,
            0x6 => self.timer_b.counter as u8,
            0x7 => (self.timer_b.counter >> 8) as u8,
            register @ 0x8..=0xB => self.tod.read(register - 8),
            0xC => self.serial_data,
            0xD => {
                let value = self.icr;
                self.icr = 0;
                self.irq = false;
                self.delay &= !(INTERRUPT[0] | INTERRUPT[1]);
                value
            }
            0xE => self.timer_a.control,
            _ => self.timer_b.control,
        }
    }

    pub fn write(&mut self, register: u8, value: u8) {
        let low = |latch: u16| (latch & 0xFF00) | value as u16;
        let high = |latch: u16| (latch & 0x00FF) | (value as u16) << 8;
        match register & 0x0F {
            0x0 => self.port_a = value,
            0x1 => self.port_b = value,
            0x2 => self.ddr_a = value,
            0x3 => self.ddr_b = value,
            0x4 => {
                self.timer_a.latch = low(self.timer_a.latch);
                self.follow_latches();
            }
            0x5 => {
                self.timer_a.latch = high(self.timer_a.latch);
                self.follow_latches();
                if self.timer_a.control & Timer::START == 0 {
                    self.delay |= LOAD_A[0];
                }
            }
            0x6 => {
                self.timer_b.latch = low(self.timer_b.latch);
                self.follow_latches();
            }
            0x7 => {
                self.timer_b.latch = high(self.timer_b.latch);
                self.follow_latches();
                if self.timer_b.control & Timer::START == 0 {
                    self.delay |= LOAD_B[0];
                }
            }
            register @ 0x8..=0xB => {
                let alarm = self.timer_b.control & 0x80 != 0;
                if self.tod.write(register - 8, value, alarm) {
                    self.raise(ICR_ALARM);
                }
            }
            0xC => {
                self.serial_data = value;
                self.serial_pending = true;
            }
            0xD => {
                if value & 0x80 != 0 {
                    self.mask |= value & 0x1F;
                } else {
                    self.mask &= !(value & 0x1F);
                }
                if self.mask & self.icr != 0 && !self.irq {
                    self.delay |= self.interrupt_stage();
                }
            }
            0xE => {
                let started = value & Timer::START != 0;
                if started && self.timer_a.control & Timer::START == 0 {
                    self.timer_a.toggle = true;
                }
                if (self.timer_a.control ^ value) & 0x40 != 0 {
                    self.serial_pending = false;
                    self.serial_count = 0;
                }
                self.timer_a.control = value & !Timer::LOAD;
                // Bit 5 counts edges on the CNT pin, which nothing in a bare C64 drives.
                self.set_counting(started && value & 0x20 == 0, COUNT_A);
                self.set_modes(value, ONE_SHOT_A, LOAD_A[0]);
            }
            _ => {
                let started = value & Timer::START != 0;
                if started && self.timer_b.control & Timer::START == 0 {
                    self.timer_b.toggle = true;
                }
                self.timer_b.control = value & !Timer::LOAD;
                // Modes 2 and 3 count timer A underflows, and mode 1 counts CNT.
                self.set_counting(started && value & 0x60 == 0, COUNT_B);
                self.set_modes(value, ONE_SHOT_B, LOAD_B[0]);
            }
        }
    }

    /// While a counter is being loaded, a latch write goes straight through to it.
    fn follow_latches(&mut self) {
        if self.delay & LOAD_A[2] != 0 {
            self.timer_a.counter = self.timer_a.latch;
        }
        if self.delay & LOAD_B[2] != 0 {
            self.timer_b.counter = self.timer_b.latch;
        }
    }

    fn set_counting(&mut self, on: bool, count: [u32; 4]) {
        if on {
            self.delay |= count[0] | count[1];
            self.feed |= count[0];
        } else {
            self.delay &= !(count[0] | count[1]);
            self.feed &= !count[0];
        }
    }

    fn set_modes(&mut self, control: u8, one_shot: u32, load: u32) {
        if control & Timer::ONE_SHOT != 0 {
            self.feed |= one_shot;
        } else {
            self.feed &= !one_shot;
        }
        if control & Timer::LOAD != 0 {
            self.delay |= load;
        }
    }

    /// Where an interrupt enters the pipeline: the older chip needs one cycle more.
    fn interrupt_stage(&self) -> u32 {
        match self.model {
            CiaModel::Mos6526 => INTERRUPT[0],
            CiaModel::Mos6526A => INTERRUPT[1],
        }
    }

    fn raise(&mut self, source: u8) {
        self.icr |= source;
        if self.mask & source != 0 {
            self.delay |= self.interrupt_stage();
        }
    }

    /// Runs one clock cycle.
    pub fn tick(&mut self) {
        // Nearly every cycle of an idle chip ends here.
        if self.delay | self.feed != 0 {
            self.tick_timers();
        }
        if self.tod.tick() {
            self.raise(ICR_ALARM);
        }
        if self.delay & INTERRUPT[1] != 0 {
            self.icr |= 0x80;
            self.irq = true;
        }
        let loaded_a = self.delay & LOAD_A[1] != 0;
        let loaded_b = self.delay & LOAD_B[1] != 0;
        self.delay = (self.delay << 1) & PIPELINE & !FIRST_STAGES | self.feed;
        if loaded_a {
            self.delay |= LOAD_A[2];
        }
        if loaded_b {
            self.delay |= LOAD_B[2];
        }
    }

    fn tick_timers(&mut self) {
        if self.delay & PULSE_A[1] != 0 {
            self.timer_a.pulse = false;
        }
        if self.delay & PULSE_B[1] != 0 {
            self.timer_b.pulse = false;
        }

        if self.delay & COUNT_A[3] != 0 {
            self.timer_a.counter = self.timer_a.counter.wrapping_sub(1);
        }
        if self.timer_a.counter == 0 && self.delay & COUNT_A[2] != 0 {
            self.timer_a.toggle = !self.timer_a.toggle;
            self.timer_a.pulse = true;
            self.delay = self.delay & !PULSE_A[1] | PULSE_A[0];
            if (self.delay | self.feed) & ONE_SHOT_A != 0 {
                self.timer_a.control &= !Timer::START;
                self.delay &= !(COUNT_A[0] | COUNT_A[1] | COUNT_A[2]);
                self.feed &= !COUNT_A[0];
            }
            // CNT is always high, so mode 3 (count while CNT is high) equals mode 2.
            if self.timer_b.control & 0x41 == 0x41 {
                self.delay |= COUNT_B[1];
            }
            self.delay |= LOAD_A[1];
            self.raise(ICR_TIMER_A);
            self.shift_serial();
        }
        if self.delay & LOAD_A[1] != 0 {
            self.timer_a.counter = self.timer_a.latch;
            self.delay &= !COUNT_A[2];
        }

        if self.delay & COUNT_B[3] != 0 {
            self.timer_b.counter = self.timer_b.counter.wrapping_sub(1);
        }
        if self.timer_b.counter == 0 && self.delay & COUNT_B[2] != 0 {
            self.timer_b.toggle = !self.timer_b.toggle;
            self.timer_b.pulse = true;
            self.delay = self.delay & !PULSE_B[1] | PULSE_B[0];
            if (self.delay | self.feed) & ONE_SHOT_B != 0 {
                self.timer_b.control &= !Timer::START;
                self.delay &= !(COUNT_B[0] | COUNT_B[1] | COUNT_B[2]);
                self.feed &= !COUNT_B[0];
            }
            self.delay |= LOAD_B[1];
            self.raise(ICR_TIMER_B);
        }
        if self.delay & LOAD_B[1] != 0 {
            self.timer_b.counter = self.timer_b.latch;
            self.delay &= !COUNT_B[2];
        }
    }

    /// Serial output runs at half the timer A rate. Only its completion interrupt is
    /// modelled; the CNT and SP pins aren't.
    fn shift_serial(&mut self) {
        if self.timer_a.control & 0x40 == 0 {
            return;
        }
        if self.serial_count == 0 && self.serial_pending {
            self.serial_pending = false;
            self.serial_count = 16;
        }
        if self.serial_count > 0 {
            self.serial_count -= 1;
            if self.serial_count == 0 {
                self.raise(ICR_SERIAL);
            }
        }
    }
}

/// The time-of-day clock. Times are BCD: tenths, seconds, minutes, hours (bit 7 is PM).
#[derive(Clone, Debug)]
struct Tod {
    time: [u8; 4],
    alarm: [u8; 4],
    /// Time frozen by reading the hours, until the tenths are read.
    latched: Option<[u8; 4]>,
    /// Writing the hours stops the clock until the tenths are written.
    stopped: bool,
    period: u32,
    cycles: u32,
    pulses: u8,
}

impl Tod {
    const MASKS: [u8; 4] = [0x0F, 0x7F, 0x7F, 0x9F];

    fn new(period: u32) -> Self {
        Tod {
            time: [0, 0, 0, 0x01],
            alarm: [0; 4],
            latched: None,
            stopped: true,
            period,
            cycles: 0,
            pulses: 0,
        }
    }

    fn read(&mut self, index: u8) -> u8 {
        if index == 3 && self.latched.is_none() {
            self.latched = Some(self.time);
        }
        let value = self.latched.unwrap_or(self.time)[index as usize];
        if index == 0 {
            self.latched = None;
        }
        value
    }

    /// Returns true if the write makes the time match the alarm.
    fn write(&mut self, index: u8, value: u8, alarm: bool) -> bool {
        let index = index as usize;
        let mut value = value & Self::MASKS[index];
        let matched = self.time == self.alarm;
        if alarm {
            self.alarm[index] = value;
        } else {
            match index {
                3 => {
                    self.stopped = true;
                    // The chip flips AM/PM when hour 12 is written.
                    if value & 0x1F == 0x12 {
                        value ^= 0x80;
                    }
                }
                0 if self.stopped => {
                    self.stopped = false;
                    self.cycles = 0;
                    self.pulses = 0;
                }
                _ => {}
            }
            self.time[index] = value;
        }
        !matched && self.time == self.alarm
    }

    /// Returns true when the alarm goes off. `period` cycles make one mains pulse, and
    /// five pulses (50 Hz) make a tenth of a second.
    fn tick(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        self.cycles += 1;
        if self.cycles < self.period {
            return false;
        }
        self.cycles = 0;
        self.pulses += 1;
        if self.pulses < 5 {
            return false;
        }
        self.pulses = 0;
        self.advance();
        self.time == self.alarm
    }

    fn advance(&mut self) {
        fn bcd_increment(value: u8) -> u8 {
            if value & 0x0F == 9 {
                (value & 0xF0).wrapping_add(0x10)
            } else {
                value + 1
            }
        }

        self.time[0] = (self.time[0] + 1) & 0x0F;
        if self.time[0] != 10 {
            return;
        }
        self.time[0] = 0;
        for digits in &mut self.time[1..=2] {
            *digits = bcd_increment(*digits) & 0x7F;
            if *digits != 0x60 {
                return;
            }
            *digits = 0;
        }
        let pm = self.time[3] & 0x80;
        self.time[3] = match self.time[3] & 0x1F {
            0x11 => 0x12 | (pm ^ 0x80),
            0x12 => 0x01 | pm,
            hour => bcd_increment(hour) & 0x1F | pm,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cia() -> Cia {
        Cia::new(CiaModel::Mos6526, 2)
    }

    fn time(cia: &mut Cia) -> [u8; 4] {
        // Hours first, because that latches the rest.
        let mut time = [0; 4];
        for register in [3, 2, 1, 0] {
            time[register as usize] = cia.read(8 + register, 0xFF, 0xFF);
        }
        time
    }

    fn set_time(cia: &mut Cia, time: [u8; 4]) {
        for register in [3, 2, 1, 0] {
            cia.write(8 + register, time[register as usize]);
        }
    }

    fn tenth(cia: &mut Cia) {
        (0..10).for_each(|_| cia.tick());
    }

    #[test]
    fn tod_rolls_over() {
        let mut cia = cia();
        for (from, to) in [
            ([9, 0x59, 0x59, 0x09], [0, 0, 0, 0x10]),
            ([9, 0x59, 0x59, 0x11], [0, 0, 0, 0x92]),
            ([9, 0x59, 0x59, 0x91], [0, 0, 0, 0x12]),
            // Writing 0x92 stores 0x12, because of the AM/PM flip.
            ([9, 0x59, 0x59, 0x92], [0, 0, 0, 0x01]),
            ([9, 0x09, 0x00, 0x01], [0, 0x10, 0, 0x01]),
        ] {
            set_time(&mut cia, from);
            tenth(&mut cia);
            assert_eq!(time(&mut cia), to, "after {from:02X?}");
        }
    }

    #[test]
    fn tod_latches_and_stops() {
        let mut cia = cia();
        set_time(&mut cia, [1, 0, 0, 1]);
        cia.read(0xB, 0xFF, 0xFF);
        tenth(&mut cia);
        assert_eq!(cia.read(0x8, 0xFF, 0xFF), 1, "still latched");
        assert_eq!(
            cia.read(0x8, 0xFF, 0xFF),
            2,
            "released by reading the tenths"
        );
        cia.write(0xB, 1);
        tenth(&mut cia);
        assert_eq!(cia.read(0x8, 0xFF, 0xFF), 2, "stopped by writing the hours");
    }

    #[test]
    fn tod_alarm_interrupts() {
        let mut cia = cia();
        cia.write(0xD, 0x80 | ICR_ALARM);
        cia.write(0xF, 0x80);
        set_time(&mut cia, [2, 0, 0, 1]);
        cia.write(0xF, 0x00);
        set_time(&mut cia, [0, 0, 0, 1]);
        // Setting either one can match on the way, so clear that.
        cia.tick();
        cia.tick();
        cia.read(0xD, 0xFF, 0xFF);
        set_time(&mut cia, [0, 0, 0, 1]);
        tenth(&mut cia);
        assert!(!cia.irq());
        tenth(&mut cia);
        cia.tick();
        assert!(cia.irq());
        assert_eq!(cia.read(0xD, 0xFF, 0xFF), 0x80 | ICR_ALARM);
        assert!(!cia.irq());
    }

    #[test]
    fn serial_output_finishes_after_sixteen_underflows() {
        let mut cia = cia();
        cia.write(0x4, 9);
        cia.write(0x5, 0);
        cia.write(0xE, 0x51);
        cia.write(0xC, 0xAA);
        let mut cycles = 0;
        while cia.read(0xD, 0xFF, 0xFF) & ICR_SERIAL == 0 {
            cia.tick();
            cycles += 1;
            assert!(cycles < 1000);
        }
        // 16 periods of 10 cycles, plus the start-up delay.
        assert!((160..170).contains(&cycles), "{cycles}");
    }

    #[test]
    fn flag_pin_interrupts_only_when_enabled() {
        let mut cia = cia();
        cia.trigger_flag();
        cia.tick();
        cia.tick();
        assert!(!cia.irq());
        cia.write(0xD, 0x80 | ICR_FLAG);
        cia.tick();
        cia.tick();
        assert!(cia.irq());
    }
}
