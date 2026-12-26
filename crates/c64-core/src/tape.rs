//! The Datasette tape recorder.

use serde::{Deserialize, Serialize};

/// Clock cycles per second of the recording. NTSC tapes are 4% off, which only matters for winding.
const CLOCK_HZ: u32 = 985_248;

/// Cycles the motor takes to reach its speed, or to stop. An approximation.
const MOTOR_DELAY: u32 = 32_000;
/// Length of a pulse that is too long for the first version of the file format, which doesn't
/// say how long it is.
const LONG_PULSE: u32 = 20_000;
/// The longest pulse that fits in a file. Longer silence becomes several.
const LONGEST_PULSE: u32 = 0xFF_FFFF;

/// The signal on a tape: the cycles between one falling edge and the next.
#[derive(Clone, Debug)]
pub struct Tape {
    pulses: Vec<u32>,
    /// During a recording, what comes after it, last pulse first. `pulses` then ends at the head.
    rest: Vec<u32>,
    /// Bytes in the file's header for the computer and television standard.
    header: [u8; 3],
    pub write_protected: bool,
    changed: bool,
}

impl Tape {
    /// An empty tape, for a European or North American (NTSC) machine.
    pub fn blank(ntsc: bool) -> Self {
        Tape {
            pulses: Vec::new(),
            rest: Vec::new(),
            header: [0, ntsc as u8, 0],
            write_protected: false,
            changed: false,
        }
    }

    /// The tape as a `.tap` file.
    pub fn to_image(&self) -> Vec<u8> {
        let mut data = Vec::new();
        for &pulse in self.pulses.iter().chain(self.rest.iter().rev()) {
            match (pulse + 4) / 8 {
                short @ 1..=0xFF => data.push(short as u8),
                _ => {
                    data.push(0);
                    data.extend(&pulse.to_le_bytes()[..3]);
                }
            }
        }
        let mut file = b"C64-TAPE-RAW\x01".to_vec();
        file.extend(self.header);
        file.extend((data.len() as u32).to_le_bytes());
        file.extend(data);
        file
    }

    /// Whether something was recorded since the tape was loaded or last marked as saved.
    pub fn changed(&self) -> bool {
        self.changed
    }

    pub fn mark_saved(&mut self) {
        self.changed = false;
    }

    /// Records a pulse, over what is on the tape.
    fn record(&mut self, pulse: u32) {
        self.changed = true;
        self.pulses.push(pulse);
        let mut left = pulse;
        while let Some(old) = self.rest.last_mut() {
            if *old > left {
                *old -= left;
                break;
            }
            left -= *old;
            self.rest.pop();
        }
    }

    /// Reads a `.tap` file.
    pub fn from_image(data: &[u8]) -> Result<Self, String> {
        if data.starts_with(b"C16-TAPE-RAW") {
            return Err("this tape is for the C16 or Plus/4".into());
        }
        if data.len() < 0x14 || !data.starts_with(b"C64-TAPE-RAW") {
            return Err("not a .tap file".into());
        }
        let version = data[0x0C];
        if version > 1 {
            return Err(format!("version {version} of .tap files is not supported"));
        }
        // The size in the header is often wrong, so everything counts.
        let mut bytes = data[0x14..].iter().map(|&byte| byte as u32);
        let mut pulses = Vec::new();
        while let Some(byte) = bytes.next() {
            pulses.push(match (byte, version) {
                (0, 0) => LONG_PULSE,
                (0, _) => {
                    let (Some(low), Some(middle), Some(high)) =
                        (bytes.next(), bytes.next(), bytes.next())
                    else {
                        break;
                    };
                    (low | middle << 8 | high << 16).max(1)
                }
                _ => byte * 8,
            });
        }
        Ok(Tape {
            pulses,
            header: [data[0x0D], data[0x0E], data[0x0F]],
            ..Tape::blank(false)
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Datasette {
    #[serde(skip)]
    tape: Option<Tape>,
    /// The PLAY key is down.
    playing: bool,
    /// So is the RECORD key. Saved states leave this out, because the tape isn't in them either.
    #[serde(skip)]
    recording: bool,
    /// The signal to record, a cycle ago.
    #[serde(skip)]
    signal: bool,
    /// The tape moves, which lags behind the computer switching the motor.
    moving: bool,
    motor_delay: u32,
    /// The pulse under the head, and the cycles since it began.
    position: usize,
    progress: u32,
}

impl Datasette {
    /// Changes the tape, which starts at its beginning. The key comes up.
    pub fn insert(&mut self, tape: Option<Tape>) {
        *self = Datasette {
            tape,
            ..Datasette::default()
        };
    }

    /// Takes the tape, which a saved state leaves out, from the recorder it replaces.
    pub(crate) fn take_media(&mut self, old: &mut Datasette) {
        old.stop_recording();
        self.tape = old.tape.take();
    }

    /// Puts in another tape without touching anything else.
    pub fn swap(&mut self, tape: Tape) {
        self.stop_recording();
        self.tape = Some(tape);
    }

    pub fn tape(&mut self) -> Option<&mut Tape> {
        self.tape.as_mut()
    }

    /// Presses PLAY or STOP.
    pub fn set_playing(&mut self, playing: bool) {
        self.stop_recording();
        self.playing = playing;
    }

    /// Presses RECORD and PLAY. What is recorded replaces what is on the tape.
    pub fn start_recording(&mut self) -> Result<(), String> {
        self.stop_recording();
        let tape = self.tape.as_mut().ok_or("There is no tape")?;
        if tape.write_protected {
            return Err("The tape is write-protected".into());
        }
        self.position = self.position.min(tape.pulses.len());
        tape.rest = tape.pulses.split_off(self.position);
        tape.rest.reverse();
        if self.progress > 0 {
            // The head is in the middle of a pulse.
            tape.record(self.progress);
            self.position += 1;
            self.progress = 0;
        }
        (self.playing, self.recording) = (true, true);
        Ok(())
    }

    fn stop_recording(&mut self) {
        if !std::mem::take(&mut self.recording) {
            return;
        }
        let Some(tape) = &mut self.tape else { return };
        // Keep the silence at the end, except for the moment it takes to press the key.
        if self.progress > LONG_PULSE {
            tape.record(self.progress);
            self.position += 1;
        }
        self.progress = 0;
        tape.pulses.extend(tape.rest.drain(..).rev());
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn rewind(&mut self) {
        self.stop_recording();
        self.position = 0;
        self.progress = 0;
    }

    /// Winds the tape by seconds of playing time, back if negative.
    pub fn wind(&mut self, seconds: i32) {
        self.stop_recording();
        let Some(tape) = &self.tape else { return };
        let mut left = seconds.unsigned_abs() as u64 * CLOCK_HZ as u64;
        self.progress = 0;
        self.position = self.position.min(tape.pulses.len());
        loop {
            let next = if seconds < 0 {
                self.position.checked_sub(1)
            } else {
                Some(self.position)
            };
            let Some(&pulse) = next.and_then(|next| tape.pulses.get(next)) else {
                return;
            };
            if left < pulse as u64 {
                return;
            }
            left -= pulse as u64;
            self.position = if seconds < 0 {
                self.position - 1
            } else {
                self.position + 1
            };
        }
    }

    /// How much of the tape has been played, from 0 to 100. None without a tape.
    pub fn percent(&self) -> Option<usize> {
        let tape = self.tape.as_ref()?;
        let length = tape.pulses.len() + tape.rest.len();
        Some(self.position.min(length) * 100 / length.max(1))
    }

    /// Runs one cycle. `signal` is the level to record. Returns true at a falling edge of the
    /// signal that is played.
    pub(crate) fn tick(&mut self, motor: bool, signal: bool) -> bool {
        // The signal comes back inverted, so this will be a falling edge.
        let rising = signal && !self.signal;
        self.signal = signal;
        if self.moving == motor {
            self.motor_delay = 0;
        } else {
            self.motor_delay += 1;
            if self.motor_delay == MOTOR_DELAY {
                self.moving = motor;
            }
        }
        if !(self.playing && self.moving) {
            return false;
        }
        let Some(tape) = &mut self.tape else {
            return false;
        };
        if self.recording {
            self.progress += 1;
            if rising || self.progress == LONGEST_PULSE {
                tape.record(self.progress);
                self.position += 1;
                self.progress = 0;
            }
            return false;
        }
        let Some(&pulse) = tape.pulses.get(self.position) else {
            // The key comes up at the end of the tape.
            self.playing = false;
            return false;
        };
        self.progress += 1;
        if self.progress < pulse {
            return false;
        }
        self.progress = 0;
        self.position += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(version: u8, pulses: &[u8]) -> Vec<u8> {
        let mut data = b"C64-TAPE-RAW".to_vec();
        data.extend([version, 0, 0, 0]);
        data.extend((pulses.len() as u32).to_le_bytes());
        data.extend(pulses);
        data
    }

    fn pulses(version: u8, data: &[u8]) -> Vec<u32> {
        Tape::from_image(&image(version, data)).unwrap().pulses
    }

    #[test]
    fn both_versions_are_read() {
        assert_eq!(pulses(0, &[0x30, 0, 0x42]), [0x180, LONG_PULSE, 0x210]);
        assert_eq!(
            pulses(1, &[0x30, 0, 1, 2, 3, 0x42]),
            [0x180, 0x030201, 0x210]
        );
        // Cut off in the middle of a long pulse.
        assert_eq!(pulses(1, &[0x30, 0, 1]), [0x180]);
        assert!(Tape::from_image(b"hello").is_err());
        assert!(Tape::from_image(&image(2, &[1])).is_err());
        assert!(pulses(1, &[]).is_empty());
    }

    #[test]
    fn plays_while_the_motor_runs() {
        let mut datasette = Datasette::default();
        datasette.insert(Some(Tape::from_image(&image(1, &[1, 2])).unwrap()));
        datasette.set_playing(true);
        let mut edges = |motor, cycles: u32| -> Vec<u32> {
            (1..=cycles)
                .filter(|_| datasette.tick(motor, false))
                .collect()
        };
        assert!(edges(false, 40_000).is_empty());
        // The tape moves in the cycle in which the motor is up to speed.
        assert_eq!(edges(true, 40_000), [MOTOR_DELAY + 7, MOTOR_DELAY + 23]);
        assert!(!datasette.is_playing());
        assert_eq!(datasette.percent(), Some(100));
        datasette.rewind();
        assert_eq!(datasette.percent(), Some(0));
    }

    #[test]
    fn files_survive() {
        let mut file = image(1, &[0x30, 0, 1, 2, 3, 0xFF]);
        file[0x0E] = 1;
        assert_eq!(Tape::from_image(&file).unwrap().to_image(), file);
        let mut tape = Tape::blank(false);
        // Lengths are rounded to 8 cycles, unless that is too short or too long for one byte.
        for pulse in [400, 403, 404, 3, 2044] {
            tape.record(pulse);
        }
        let data = [50, 50, 51, 0, 3, 0, 0, 0, 0xFC, 7, 0];
        assert_eq!(tape.to_image(), image(1, &data));
    }

    #[test]
    fn recording_replaces_what_was_there() {
        let mut datasette = Datasette::default();
        assert!(datasette.start_recording().is_err());
        datasette.insert(Some(Tape::from_image(&image(1, &[100; 5])).unwrap()));
        datasette.set_playing(true);
        // Up to the middle of the second pulse.
        for _ in 0..MOTOR_DELAY - 1 + 1200 {
            datasette.tick(true, false);
        }
        datasette.start_recording().unwrap();
        // One pulse of 900 cycles, and a short rest.
        for cycle in 1..=1000 {
            datasette.tick(true, cycle >= 900);
        }
        assert!(datasette.is_playing() && datasette.is_recording());
        datasette.set_playing(false);
        let tape = datasette.tape().unwrap();
        assert!(tape.changed());
        // 800, then 400 of the second pulse, and 300 left of the third.
        assert_eq!(tape.pulses, [800, 400, 900, 300, 800, 800]);
        assert_eq!(datasette.position, 3);

        datasette.tape().unwrap().write_protected = true;
        assert!(datasette.start_recording().is_err());
    }

    #[test]
    fn winding_counts_playing_time() {
        // Ten pulses of about half a second each.
        let half = (CLOCK_HZ / 2).to_le_bytes();
        let data = [0, half[0], half[1], half[2]].repeat(10);
        let mut datasette = Datasette::default();
        datasette.wind(5);
        datasette.insert(Some(Tape::from_image(&image(1, &data)).unwrap()));
        datasette.wind(3);
        assert_eq!(datasette.percent(), Some(60));
        datasette.wind(-1);
        assert_eq!(datasette.percent(), Some(40));
        datasette.wind(100);
        assert_eq!(datasette.percent(), Some(100));
        datasette.wind(-100);
        assert_eq!(datasette.percent(), Some(0));
    }
}
