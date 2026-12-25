//! Plays a joystick on the PC keyboard: the numeric keypad with 0, 5 or right CTRL as fire
//! button and, when switched on with F9, also the arrow keys.

use c64_core::keyboard::joystick::{DOWN, FIRE, LEFT, RIGHT, UP};
use minifb::{Key, KeyRepeat, Window};

const KEYPAD: &[(Key, u8)] = &[
    (Key::NumPad8, UP),
    (Key::NumPad2, DOWN),
    (Key::NumPad4, LEFT),
    (Key::NumPad6, RIGHT),
    (Key::NumPad7, UP | LEFT),
    (Key::NumPad9, UP | RIGHT),
    (Key::NumPad1, DOWN | LEFT),
    (Key::NumPad3, DOWN | RIGHT),
    (Key::NumPad0, FIRE),
    (Key::NumPad5, FIRE),
    (Key::RightCtrl, FIRE),
];

pub const ARROWS: &[(Key, u8)] = &[
    (Key::Up, UP),
    (Key::Down, DOWN),
    (Key::Left, LEFT),
    (Key::Right, RIGHT),
];

pub struct Joystick {
    /// Port 1 or 2.
    pub port: usize,
    pub use_arrows: bool,
}

impl Joystick {
    /// Handles F9 and F10. Returns whether a setting changed.
    pub fn change_settings(&mut self, window: &Window) -> bool {
        let arrows = window.is_key_pressed(Key::F9, KeyRepeat::No);
        let port = window.is_key_pressed(Key::F10, KeyRepeat::No);
        self.use_arrows ^= arrows;
        if port {
            self.port = 3 - self.port;
        }
        arrows || port
    }

    /// The closed switches.
    pub fn switches(&self, window: &Window) -> u8 {
        let arrows = if self.use_arrows { ARROWS } else { &[] };
        KEYPAD
            .iter()
            .chain(arrows)
            .filter(|&&(key, _)| window.is_key_down(key))
            .fold(0, |switches, &(_, switch)| switches | switch)
    }

    pub fn title(&self) -> String {
        let keys = if self.use_arrows {
            "keypad and arrow keys"
        } else {
            "keypad"
        };
        format!("C64 - joystick {} on {keys}", self.port)
    }
}
