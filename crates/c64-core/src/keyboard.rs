//! The 8x8 keyboard matrix. CIA 1 port A connects to the columns and port B to the rows.

/// The C64's keys. The value is the matrix position: column times 8, plus row.
#[rustfmt::skip]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub enum Key {
    Delete, Return, CursorRight, F7, F1, F3, F5, CursorDown,
    Num3, W, A, Num4, Z, S, E, LeftShift,
    Num5, R, D, Num6, C, F, T, X,
    Num7, Y, G, Num8, B, H, U, V,
    Num9, I, J, Num0, M, K, O, N,
    Plus, P, L, Minus, Period, Colon, At, Comma,
    Pound, Asterisk, Semicolon, Home, RightShift, Equals, UpArrow, Slash,
    Num1, LeftArrow, Control, Num2, Space, Commodore, Q, RunStop,
}

impl Key {
    /// The key that types a character, and whether it needs SHIFT. Letters give the unshifted
    /// key, which types capitals after power-on.
    pub fn for_char(c: char) -> Option<(Key, bool)> {
        use Key::*;
        const LETTERS: [Key; 26] = [
            A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
        ];
        const DIGITS: [Key; 10] = [Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9];
        Some(match c {
            'a'..='z' => (LETTERS[(c as u8 - b'a') as usize], false),
            'A'..='Z' => (LETTERS[(c as u8 - b'A') as usize], false),
            '0'..='9' => (DIGITS[(c as u8 - b'0') as usize], false),
            '!'..=')' => (DIGITS[(c as u8 - b' ') as usize], true),
            ' ' => (Space, false),
            '\n' => (Return, false),
            '+' => (Plus, false),
            '-' => (Minus, false),
            '*' => (Asterisk, false),
            '/' => (Slash, false),
            '=' => (Equals, false),
            '.' => (Period, false),
            ',' => (Comma, false),
            ':' => (Colon, false),
            ';' => (Semicolon, false),
            '@' => (At, false),
            '^' => (UpArrow, false),
            '<' => (Comma, true),
            '>' => (Period, true),
            '?' => (Slash, true),
            '[' => (Colon, true),
            ']' => (Semicolon, true),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Keyboard {
    /// One bit per row for each column, set while the key is held.
    pressed: [u8; 8],
}

impl Keyboard {
    pub fn set_key(&mut self, key: Key, pressed: bool) {
        let (column, row) = (key as usize / 8, key as usize % 8);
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
        keys.set_key(Key::A, true);
        assert_eq!(keys.lines(0xFD, 0xFF), (0xFD, 0xFB));
        assert_eq!(keys.lines(0xFE, 0xFF), (0xFE, 0xFF));
        assert_eq!(keys.lines(0xFF, 0xFB), (0xFD, 0xFB));
        keys.set_key(Key::A, false);
        assert_eq!(keys.lines(0x00, 0xFF), (0x00, 0xFF));
    }

    #[test]
    fn three_keys_ghost_a_fourth() {
        let mut keys = Keyboard::default();
        for key in [Key::Delete, Key::Return, Key::Num3] {
            keys.set_key(key, true);
        }
        // Only column 1 is driven, but row 1 is reached through column 0.
        assert_eq!(keys.lines(0xFD, 0xFF).1, 0xFC);
    }
}
