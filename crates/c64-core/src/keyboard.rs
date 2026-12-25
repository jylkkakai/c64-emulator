//! The 8x8 keyboard matrix. CIA 1 port A connects to the columns and port B to the rows.

#[derive(Clone, Debug, Default)]
pub struct Keyboard {
    /// One bit per row for each column, set while the key is held.
    pressed: [u8; 8],
}

impl Keyboard {
    /// `column` is the port A bit and `row` the port B bit, both 0-7.
    pub fn set_key(&mut self, column: usize, row: usize, pressed: bool) {
        if pressed {
            self.pressed[column] |= 1 << row;
        } else {
            self.pressed[column] &= !(1 << row);
        }
    }

    pub fn release_all(&mut self) {
        self.pressed = [0; 8];
    }

    /// Levels of the (port A, port B) lines, given the levels the CIA drives. A held key joins
    /// its two lines, and a low level wins. Three held keys can therefore pull down a fourth
    /// position, as on the real keyboard.
    pub fn lines(&self, mut a: u8, mut b: u8) -> (u8, u8) {
        loop {
            let before = (a, b);
            for (column, &rows) in self.pressed.iter().enumerate() {
                let mask = 1 << column;
                if a & mask == 0 {
                    b &= !rows;
                }
                if rows & !b != 0 {
                    a &= !mask;
                }
            }
            if (a, b) == before {
                return before;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_in_both_directions() {
        let mut keys = Keyboard::default();
        keys.set_key(1, 2, true); // A
        assert_eq!(keys.lines(0xFD, 0xFF), (0xFD, 0xFB));
        assert_eq!(keys.lines(0xFE, 0xFF), (0xFE, 0xFF));
        assert_eq!(keys.lines(0xFF, 0xFB), (0xFD, 0xFB));
        keys.set_key(1, 2, false);
        assert_eq!(keys.lines(0x00, 0xFF), (0x00, 0xFF));
    }

    #[test]
    fn three_keys_ghost_a_fourth() {
        let mut keys = Keyboard::default();
        for (column, row) in [(0, 0), (0, 1), (1, 0)] {
            keys.set_key(column, row, true);
        }
        // Only column 1 is driven, but row 1 is reached through column 0.
        assert_eq!(keys.lines(0xFD, 0xFF).1, 0xFC);
    }
}
