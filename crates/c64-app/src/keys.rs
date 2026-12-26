//! Maps the PC keyboard to the C64's by position, so SHIFT+2 is a quote as on the C64.

use crate::joystick::ARROWS;
use c64_core::keyboard::Key as C64Key;
use c64_core::memory::Memory;
use minifb::{Key, Window};

#[rustfmt::skip]
const KEYS: &[(Key, C64Key)] = &[
    (Key::A, C64Key::A), (Key::B, C64Key::B), (Key::C, C64Key::C), (Key::D, C64Key::D),
    (Key::E, C64Key::E), (Key::F, C64Key::F), (Key::G, C64Key::G), (Key::H, C64Key::H),
    (Key::I, C64Key::I), (Key::J, C64Key::J), (Key::K, C64Key::K), (Key::L, C64Key::L),
    (Key::M, C64Key::M), (Key::N, C64Key::N), (Key::O, C64Key::O), (Key::P, C64Key::P),
    (Key::Q, C64Key::Q), (Key::R, C64Key::R), (Key::S, C64Key::S), (Key::T, C64Key::T),
    (Key::U, C64Key::U), (Key::V, C64Key::V), (Key::W, C64Key::W), (Key::X, C64Key::X),
    (Key::Y, C64Key::Y), (Key::Z, C64Key::Z),
    (Key::Key0, C64Key::Num0), (Key::Key1, C64Key::Num1), (Key::Key2, C64Key::Num2),
    (Key::Key3, C64Key::Num3), (Key::Key4, C64Key::Num4), (Key::Key5, C64Key::Num5),
    (Key::Key6, C64Key::Num6), (Key::Key7, C64Key::Num7), (Key::Key8, C64Key::Num8),
    (Key::Key9, C64Key::Num9),
    (Key::Backquote, C64Key::LeftArrow), (Key::Minus, C64Key::Plus), (Key::Equal, C64Key::Minus),
    (Key::Insert, C64Key::Pound), (Key::Backspace, C64Key::Delete), (Key::Home, C64Key::Home),
    (Key::LeftBracket, C64Key::At), (Key::RightBracket, C64Key::Asterisk),
    (Key::Delete, C64Key::UpArrow), (Key::Enter, C64Key::Return),
    (Key::NumPadEnter, C64Key::Return),
    (Key::Semicolon, C64Key::Colon), (Key::Apostrophe, C64Key::Semicolon),
    (Key::Backslash, C64Key::Equals),
    (Key::Comma, C64Key::Comma), (Key::Period, C64Key::Period), (Key::Slash, C64Key::Slash),
    (Key::Space, C64Key::Space), (Key::Escape, C64Key::RunStop), (Key::Tab, C64Key::Control),
    (Key::LeftCtrl, C64Key::Commodore),
    (Key::LeftShift, C64Key::LeftShift), (Key::RightShift, C64Key::RightShift),
    (Key::F1, C64Key::F1), (Key::F3, C64Key::F3), (Key::F5, C64Key::F5), (Key::F7, C64Key::F7),
    (Key::Down, C64Key::CursorDown), (Key::Right, C64Key::CursorRight),
    (Key::NumPadPlus, C64Key::Plus), (Key::NumPadMinus, C64Key::Minus),
    (Key::NumPadAsterisk, C64Key::Asterisk),
];

/// Keys the C64 only has as SHIFT combinations.
const SHIFTED: &[(Key, C64Key)] = &[
    (Key::Up, C64Key::CursorDown),
    (Key::Left, C64Key::CursorRight),
    (Key::F2, C64Key::F1),
    (Key::F4, C64Key::F3),
    (Key::F6, C64Key::F5),
    (Key::F8, C64Key::F7),
];

/// Passes on the keys that are down. The arrow keys can be left out, for use as a joystick.
pub fn update(window: &Window, memory: &mut Memory, skip_arrows: bool, alt: bool) {
    let is_down = |key| {
        window.is_key_down(key) && !(skip_arrows && ARROWS.iter().any(|&(arrow, _)| arrow == key))
    };
    memory.keyboard.release_all();
    memory.restore_key = false;
    // Together with Alt, keys are for the emulator.
    if alt {
        return;
    }
    for &(key, c64_key) in KEYS {
        if is_down(key) {
            memory.keyboard.set_key(c64_key, true);
        }
    }
    for &(key, c64_key) in SHIFTED {
        if is_down(key) {
            memory.keyboard.set_key(c64_key, true);
            memory.keyboard.set_key(C64Key::RightShift, true);
        }
    }
    memory.restore_key = window.is_key_down(Key::PageUp);
}
