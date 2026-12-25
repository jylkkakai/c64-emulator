//! The emulator in a window.

mod audio;
mod joystick;
mod keys;

use audio::Audio;
use c64_core::cia::CiaModel;
use c64_core::machine::{C64, CLOCK_HZ, CYCLES_PER_LINE, LINES};
use c64_core::video::{FRAME_HEIGHT, FRAME_WIDTH, PALETTE};
use joystick::Joystick;
use minifb::{Key, KeyRepeat, ScaleMode, Window, WindowOptions};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: c64 [--roms FOLDER] [PROGRAM.prg]";

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut folder = c64_files::default_rom_folder();
    let mut program: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--roms" => folder = PathBuf::from(args.next().ok_or(USAGE)?),
            option if option.starts_with('-') => return Err(USAGE.into()),
            file if program.is_none() => program = Some(PathBuf::from(file)),
            _ => return Err(USAGE.into()),
        }
    }
    let mut c64 = C64::new(c64_files::load_roms(&folder)?, None, CiaModel::Mos6526);
    if let Some(file) = program {
        let name = file.display();
        let prg = std::fs::read(&file).map_err(|e| format!("{name}: {e}"))?;
        c64.start_prg(&prg).map_err(|e| format!("{name}: {e}"))?;
    }

    let mut audio = match Audio::new() {
        Ok(audio) => {
            c64.memory.sid.set_sample_rate(audio.sample_rate());
            Some(audio)
        }
        Err(e) => {
            eprintln!("No sound: {e}");
            None
        }
    };
    let mut muted = false;

    let mut joystick = Joystick {
        port: 2,
        use_arrows: false,
    };
    let options = WindowOptions {
        resize: true,
        scale_mode: ScaleMode::AspectRatioStretch,
        ..WindowOptions::default()
    };
    let mut window = Window::new(
        &joystick.title(),
        FRAME_WIDTH * 2,
        FRAME_HEIGHT * 2,
        options,
    )
    .map_err(|e| e.to_string())?;
    window.set_target_fps(0);

    let frame_time =
        Duration::from_secs_f64(CYCLES_PER_LINE as f64 * LINES as f64 / CLOCK_HZ as f64);
    let mut next_frame = Instant::now();
    let mut pixels = vec![0; FRAME_WIDTH * FRAME_HEIGHT];
    while window.is_open() {
        if window.is_key_pressed(Key::F12, KeyRepeat::No) {
            c64.reset();
        }
        if joystick.change_settings(&window) {
            window.set_title(&joystick.title());
        }
        keys::update(&window, &mut c64.memory, joystick.use_arrows);
        c64.memory
            .keyboard
            .set_joystick(joystick.port, joystick.switches(&window));
        c64.memory.keyboard.set_joystick(3 - joystick.port, 0);
        muted ^= window.is_key_pressed(Key::F11, KeyRepeat::No);
        c64.run_frame();
        if let Some(audio) = &mut audio {
            let mut samples = c64.memory.sid.take_samples();
            if muted {
                samples.fill(0.0);
            }
            c64.memory.sid.set_sample_rate(audio.play(&samples));
        }
        for (pixel, &color) in pixels.iter_mut().zip(c64.frame()) {
            *pixel = PALETTE[color as usize];
        }
        window
            .update_with_buffer(&pixels, FRAME_WIDTH, FRAME_HEIGHT)
            .map_err(|e| e.to_string())?;

        next_frame += frame_time;
        let now = Instant::now();
        if next_frame > now {
            std::thread::sleep(next_frame - now);
        } else if now - next_frame > Duration::from_millis(200) {
            // Too far behind, for example after the computer slept: don't race to catch up.
            next_frame = now;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
