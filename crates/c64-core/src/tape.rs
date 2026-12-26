//! The Datasette tape recorder. It only plays; recording isn't supported.

/// Clock cycles per second of the recording. NTSC tapes are 4% off, which only matters for winding.
const CLOCK_HZ: u32 = 985_248;
use serde::{Deserialize, Serialize};

/// Cycles the motor takes to reach its speed, or to stop. An approximation.
const MOTOR_DELAY: u32 = 32_000;
/// Length of a pulse that is too long for the first version of the file format, which doesn't
/// say how long it is.
const LONG_PULSE: u32 = 20_000;

/// The signal on a tape: the cycles between one falling edge and the next.
#[derive(Clone, Debug)]
pub struct Tape {
    pulses: Vec<u32>,
}

impl Tape {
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
        if pulses.is_empty() {
            return Err("the tape is empty".into());
        }
        Ok(Tape { pulses })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Datasette {
    #[serde(skip)]
    tape: Option<Tape>,
    /// The PLAY key is down.
    playing: bool,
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
        self.tape = old.tape.take();
    }

    /// Puts in another tape without touching anything else.
    pub fn swap(&mut self, tape: Tape) {
        self.tape = Some(tape);
    }

    /// Presses PLAY or STOP.
    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn rewind(&mut self) {
        self.position = 0;
        self.progress = 0;
    }

    /// Winds the tape by seconds of playing time, back if negative.
    pub fn wind(&mut self, seconds: i32) {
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
        let length = self.tape.as_ref()?.pulses.len();
        Some(self.position.min(length) * 100 / length)
    }

    /// Runs one cycle. Returns true at a falling edge of the signal.
    pub(crate) fn tick(&mut self, motor: bool) -> bool {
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
        let Some(tape) = &self.tape else { return false };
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
        assert!(Tape::from_image(&image(1, &[])).is_err());
    }

    #[test]
    fn plays_while_the_motor_runs() {
        let mut datasette = Datasette::default();
        datasette.insert(Some(Tape::from_image(&image(1, &[1, 2])).unwrap()));
        datasette.set_playing(true);
        let mut edges = |motor, cycles: u32| -> Vec<u32> {
            (1..=cycles).filter(|_| datasette.tick(motor)).collect()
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
