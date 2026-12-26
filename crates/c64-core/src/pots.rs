//! The analogue inputs of the control ports, for paddles and the 1351 mouse. The SID measures
//! them, and CIA 1 selects the port.

use serde::{Deserialize, Serialize};

/// Reads as if nothing is plugged in. Paddles turned fully to the left give the same.
pub const DISCONNECTED: u8 = 0xFF;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pots {
    /// X and Y for each port.
    ports: [[u8; 2]; 2],
}

impl Default for Pots {
    fn default() -> Self {
        Pots {
            ports: [[DISCONNECTED; 2]; 2],
        }
    }
}

impl Pots {
    /// Sets the X and Y values of the device in port 1 or 2. Paddles go down when turned to the
    /// right.
    pub fn set(&mut self, port: usize, values: [u8; 2]) {
        self.ports[port - 1] = values;
    }

    /// What the SID measures, given CIA 1's port A. Bit 6 selects port 1, and bit 7 port 2.
    pub(crate) fn measure(&self, port_a: u8) -> [u8; 2] {
        let selected = |port: usize| port_a & 0x40 << port != 0;
        std::array::from_fn(|axis| {
            let [first, second] = [0, 1].map(|port| {
                if selected(port) {
                    self.ports[port][axis]
                } else {
                    DISCONNECTED
                }
            });
            match (first as u16, second as u16) {
                (0xFF, _) => second,
                (_, 0xFF) => first,
                (0, 0) => 0,
                // Two resistors in parallel.
                (a, b) => (a * b / (a + b)) as u8,
            }
        })
    }
}

/// The values a 1351 mouse gives at a position, which counts to the right and up. It only passes
/// on the lowest six bits, so programs must look at how the value changes.
pub fn mouse_1351(x: i32, y: i32) -> [u8; 2] {
    [x, y].map(|position| 0x40 + 2 * (position & 0x3F) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_a_selects_the_port() {
        let mut pots = Pots::default();
        assert_eq!(pots.measure(0xC0), [0xFF, 0xFF]);
        pots.set(1, [100, 0]);
        assert_eq!(pots.measure(0x40), [100, 0]);
        assert_eq!(pots.measure(0x80), [0xFF, 0xFF]);
        assert_eq!(pots.measure(0xC0), [100, 0]);
        pots.set(2, [100, 0]);
        assert_eq!(pots.measure(0xC0), [50, 0]);
        assert_eq!(pots.measure(0x3F), [0xFF, 0xFF]);
    }

    #[test]
    fn mouse_positions_wrap() {
        assert_eq!(mouse_1351(0, 63), [0x40, 0xBE]);
        assert_eq!(mouse_1351(64, -1), [0x40, 0xBE]);
    }
}
