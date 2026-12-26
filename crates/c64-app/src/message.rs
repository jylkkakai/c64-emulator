//! Short messages at the bottom of the picture, in the C64's own letters.

use c64_core::video::{FRAME_HEIGHT, FRAME_WIDTH};
use std::time::{Duration, Instant};

const DURATION: Duration = Duration::from_secs(4);
const TOP: usize = FRAME_HEIGHT - 16;
const WHITE: u32 = 0xFFFFFF;

#[derive(Default)]
pub struct Message(Option<(String, Instant)>);

impl Message {
    pub fn show(&mut self, text: String) {
        self.0 = Some((text, Instant::now()));
    }

    pub fn draw(&mut self, pixels: &mut [u32], characters: &[u8; 0x1000]) {
        self.0.take_if(|(_, since)| since.elapsed() > DURATION);
        let Some((text, _)) = &self.0 else {
            return;
        };
        for y in 0..12 {
            pixels[(TOP - 2 + y) * FRAME_WIDTH..][..FRAME_WIDTH].fill(0);
        }
        for (i, c) in text.chars().take(FRAME_WIDTH / 8 - 2).enumerate() {
            let code = match c.to_ascii_uppercase() {
                c @ ' '..='?' => c as usize,
                c @ '@'..='Z' => c as usize - '@' as usize,
                // There is no underscore, but a line at the bottom.
                '_' => 0x6F,
                _ => '?' as usize,
            };
            for y in 0..8 {
                let row = characters[code * 8 + y];
                for x in (0..8).filter(|x| row & 0x80 >> x != 0) {
                    pixels[(TOP + y) * FRAME_WIDTH + (i + 1) * 8 + x] = WHITE;
                }
            }
        }
    }
}
