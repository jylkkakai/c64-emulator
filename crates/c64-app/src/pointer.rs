//! Lets the PC's mouse play a 1351 mouse or a pair of paddles.

use crate::native::Native;
use c64_core::keyboard::joystick::{FIRE, LEFT, RIGHT, UP};
use c64_core::pots::{DISCONNECTED, mouse_1351};
use c64_core::video::FRAME_WIDTH;
use minifb::{MouseButton, Window};

/// Programs see only the lowest six bits of the position, about once a frame. A longer step
/// would look like one in the other direction.
const LONGEST_STEP: f32 = 31.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Device {
    None,
    Mouse,
    Paddles,
}

/// What is plugged into the control port.
pub struct Signals {
    pub pots: [u8; 2],
    pub switches: u8,
}

pub struct Pointer {
    device: Device,
    /// Whether the PC's mouse works for the C64 now, instead of moving the PC's cursor.
    captured: bool,
    /// The click that captured the mouse isn't over, and not meant for the C64.
    ignore_buttons: bool,
    /// Position to the right and down, in C64 pixels or paddle steps.
    position: [f32; 2],
}

impl Pointer {
    pub fn new(device: Device) -> Self {
        Pointer {
            device,
            captured: false,
            ignore_buttons: false,
            position: [128.0; 2],
        }
    }

    pub fn captured(&self) -> bool {
        self.captured
    }

    /// Switches to the next device, and returns a message about it.
    pub fn next_device(&mut self, native: &mut Native, port: usize) -> String {
        self.device = match self.device {
            Device::None => Device::Mouse,
            Device::Mouse => Device::Paddles,
            Device::Paddles => Device::None,
        };
        self.position = [128.0; 2];
        self.captured = self.device != Device::None;
        native.capture_mouse(self.captured);
        match self.device {
            Device::None => "Mouse off".into(),
            Device::Mouse => format!("Mouse in port {port}"),
            Device::Paddles => format!("Paddles in port {port}"),
        }
    }

    /// Follows the PC's mouse. Call it once for each frame, which is `height` pixels high.
    pub fn update(&mut self, window: &Window, native: &mut Native, height: usize) -> Signals {
        let left = window.get_mouse_down(MouseButton::Left);
        let right = window.get_mouse_down(MouseButton::Right);
        self.ignore_buttons &= left || right;
        if self.captured {
            if let Some(motion) = native.mouse_motion(window) {
                let (window_width, window_height) = window.get_size();
                let scale = (window_width as f32 / FRAME_WIDTH as f32)
                    .min(window_height as f32 / height as f32);
                self.move_by(motion.map(|distance| distance / scale.max(1.0)));
            } else {
                // Another window is in front.
                self.captured = false;
                native.capture_mouse(false);
            }
        } else if self.device != Device::None && left && native.mouse_is_inside(window) {
            self.captured = true;
            self.ignore_buttons = true;
            native.capture_mouse(true);
        }
        let usable = self.captured && !self.ignore_buttons;
        self.signals(usable && left, usable && right)
    }

    fn move_by(&mut self, motion: [f32; 2]) {
        for (position, distance) in self.position.iter_mut().zip(motion) {
            *position += distance.clamp(-LONGEST_STEP, LONGEST_STEP);
            match self.device {
                Device::Paddles => *position = position.clamp(0.0, 255.0),
                // Small numbers keep their fractions exact.
                _ => *position = position.rem_euclid(256.0),
            }
        }
    }

    fn signals(&self, left: bool, right: bool) -> Signals {
        let [x, y] = self.position.map(|position| position.floor() as i32);
        let (pots, left_switch, right_switch) = match self.device {
            Device::None => ([DISCONNECTED; 2], 0, 0),
            Device::Mouse => (mouse_1351(x, -y), FIRE, UP),
            Device::Paddles => ([x, y].map(|position| 255 - position as u8), LEFT, RIGHT),
        };
        Signals {
            pots,
            switches: (left_switch * left as u8) | (right_switch * right as u8),
        }
    }

    /// For the window's title.
    pub fn title(&self, port: usize) -> String {
        let device = match self.device {
            Device::None => return String::new(),
            Device::Mouse => "mouse",
            Device::Paddles => "paddles",
        };
        let hint = if self.captured { "" } else { " (click to use)" };
        format!(", {device} in port {port}{hint}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a program sees the mouse move, from two values.
    fn step(before: u8, after: u8) -> i32 {
        let difference = (after.wrapping_sub(before) & 0x7F) as i32;
        (if difference < 64 {
            difference
        } else {
            difference - 128
        }) / 2
    }

    #[test]
    fn the_mouse_moves_as_far_as_the_pc_mouse() {
        let mut pointer = Pointer::new(Device::Mouse);
        let mut total = [0, 0];
        for motion in [[30.5, -20.0], [0.25, 0.0], [0.25, 0.0], [-3.0, 31.0]].repeat(20) {
            let before = pointer.signals(false, false).pots;
            pointer.move_by(motion);
            let after = pointer.signals(false, false).pots;
            total[0] += step(before[0], after[0]);
            total[1] += step(before[1], after[1]);
        }
        // The mouse counts upwards.
        assert_eq!(total, [28 * 20, -11 * 20]);
    }

    #[test]
    fn fast_moves_keep_their_direction() {
        let mut pointer = Pointer::new(Device::Mouse);
        let before = pointer.signals(false, false).pots;
        pointer.move_by([500.0, 500.0]);
        let after = pointer.signals(false, false).pots;
        assert_eq!(step(before[0], after[0]), 31);
        assert_eq!(step(before[1], after[1]), -31);
    }

    #[test]
    fn paddles_stop_at_their_ends() {
        let mut pointer = Pointer::new(Device::Paddles);
        (0..10).for_each(|_| pointer.move_by([20.0, -20.0]));
        let signals = pointer.signals(true, false);
        assert_eq!((signals.pots, signals.switches), ([0, 255], LEFT));
        assert_eq!(pointer.signals(false, true).switches, RIGHT);
    }
}
