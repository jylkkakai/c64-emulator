//! The emulator in a window.

mod audio;
mod disks;
mod joystick;
mod keys;
mod message;
mod native;
mod pointer;
mod session;

use audio::Audio;
use c64_core::machine::Chips;
use c64_core::pots::Pots;
use c64_core::video::{FRAME_WIDTH, PALETTE};
use joystick::Joystick;
use message::Message;
use minifb::{Key, KeyRepeat, ScaleMode, Window, WindowOptions};
use native::Native;
use pointer::{Device, Pointer};
use session::{Hardware, Session};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: c64 [--c64c] [--ntsc] [--mouse | --paddles] [--roms FOLDER] [--drive9 DISK] [CARTRIDGE.crt] [FILE.prg | .t64 | .tap | .d64 | .g64 ...]";

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut chips = Chips::C64;
    let mut ntsc = false;
    let mut device = Device::None;
    let mut folder = c64_files::default_rom_folder();
    let mut files = Vec::new();
    let mut disks_9 = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--c64c" => chips = Chips::C64C,
            "--ntsc" => ntsc = true,
            "--mouse" => device = Device::Mouse,
            "--paddles" => device = Device::Paddles,
            "--drive9" => disks_9.push(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--roms" => folder = PathBuf::from(args.next().ok_or(USAGE)?),
            option if option.starts_with('-') => return Err(USAGE.into()),
            file => files.push(PathBuf::from(file)),
        }
    }
    if ntsc {
        chips = chips.ntsc();
    }
    let hardware = Hardware {
        chips,
        roms: c64_files::load_roms(&folder)?,
        drive: c64_files::load_drive_rom(&folder)?,
    };
    let mut session = Session::start(&hardware, &files, &disks_9)?;

    let mut audio = match Audio::new() {
        Ok(audio) => {
            session.c64.memory.sid.set_sample_rate(audio.sample_rate());
            Some(audio)
        }
        Err(e) => {
            eprintln!("No sound: {e}");
            None
        }
    };
    let mut muted = false;
    let mut fast = false;

    let mut joystick = Joystick {
        port: 2,
        use_arrows: false,
    };
    let options = WindowOptions {
        resize: true,
        scale_mode: ScaleMode::AspectRatioStretch,
        ..WindowOptions::default()
    };
    let height = chips.timing().frame_height;
    let mut window =
        Window::new("C64", FRAME_WIDTH * 2, height * 2, options).map_err(|e| e.to_string())?;
    window.set_target_fps(0);
    let mut native = Native::new(&window);
    let mut message = Message::default();
    let mut pointer = Pointer::new(device);
    let mut fullscreen = false;
    let mut cursor_visible = true;

    let mut next_frame = Instant::now();
    let mut pixels = Vec::new();
    let mut title = String::new();
    while window.is_open() {
        let mut results = Vec::new();
        if let Some(drop) = native.dropped() {
            results.push(if drop.control {
                session.insert_disks(&hardware, 1, &drop.files)
            } else if drop.shift {
                session.insert(&hardware, &drop.files)
            } else {
                restart(&mut session, &hardware, &drop.files, audio.as_ref())
            });
        }
        let pressed = |key| window.is_key_pressed(key, KeyRepeat::No);
        let alt = native.alt(&window);
        if alt {
            if pressed(Key::S) {
                results.push(session.save_state());
            }
            if pressed(Key::L) {
                results.push(session.load_state());
            }
            if pressed(Key::P) {
                results.push(session.play_tape());
            }
            if pressed(Key::R) {
                results.push(session.wind_tape(None));
            }
            if pressed(Key::C) {
                results.push(session.record_tape());
            }
            if pressed(Key::Key1) {
                results.push(session.new_tape());
            }
            for (key, seconds) in [(Key::Left, -10), (Key::Right, 10)] {
                if window.is_key_pressed(key, KeyRepeat::Yes) {
                    results.push(session.wind_tape(Some(seconds)));
                }
            }
            for (key, index) in [(Key::Key8, 0), (Key::Key9, 1)] {
                if pressed(key) {
                    results.push(session.new_disk(&hardware, index));
                }
            }
            if pressed(Key::W) {
                fast = !fast;
                let text = if fast { "Full speed" } else { "Normal speed" };
                results.push(Ok(text.into()));
            }
            if pressed(Key::Enter) {
                fullscreen = native.toggle_fullscreen();
            }
            if pressed(Key::M) {
                results.push(Ok(pointer.next_device(&mut native, 3 - joystick.port)));
            }
        }
        if pressed(Key::PageDown) {
            let shift = window.is_key_down(Key::LeftShift) || window.is_key_down(Key::RightShift);
            let result = if shift {
                session.next_in_drive_9()
            } else {
                session.next()
            };
            results.extend(result.transpose());
        }
        for result in results {
            message.show(result.unwrap_or_else(|error| {
                eprintln!("{error}");
                error
            }));
        }
        let c64 = &mut session.c64;
        if window.is_key_pressed(Key::F12, KeyRepeat::No) {
            c64.reset();
        }
        if window.is_key_pressed(Key::End, KeyRepeat::No)
            && let Some(cartridge) = &mut c64.memory.cartridge
        {
            cartridge.freeze();
        }
        joystick.change_settings(&window);
        keys::update(&window, &mut c64.memory, joystick.use_arrows, alt);
        c64.memory
            .keyboard
            .set_joystick(joystick.port, joystick.switches(&window));
        // The mouse or paddles are in the other port.
        let height = c64.chips().timing().frame_height;
        let signals = pointer.update(&window, &mut native, height);
        c64.memory
            .keyboard
            .set_joystick(3 - joystick.port, signals.switches);
        c64.memory.pots = Pots::default();
        c64.memory.pots.set(3 - joystick.port, signals.pots);
        // Windows counts the calls, so make them only for changes.
        if cursor_visible == (fullscreen || pointer.captured()) {
            cursor_visible = !cursor_visible;
            window.set_cursor_visibility(cursor_visible);
        }
        muted ^= window.is_key_pressed(Key::F11, KeyRepeat::No);
        // A loaded state can come from a machine with another television standard.
        let timing = c64.chips().timing();
        let frame_cycles = timing.cycles_per_line as f64 * timing.lines as f64;
        let frame_time = Duration::from_secs_f64(frame_cycles / timing.clock_hz as f64);
        c64.run_frame();
        if fast {
            // As many as fit in the time of one, without sound.
            let start = Instant::now();
            while start.elapsed() < frame_time.mul_f64(0.8) {
                c64.run_frame();
            }
            c64.memory.sid.take_samples();
        } else if let Some(audio) = &mut audio {
            let mut samples = c64.memory.sid.take_samples();
            if muted {
                samples.fill(0.0);
            }
            c64.memory.sid.set_sample_rate(audio.play(&samples));
        }
        pixels.clear();
        pixels.extend(c64.frame().iter().map(|&color| PALETTE[color as usize]));
        message.draw(&mut pixels, &hardware.roms.character);
        let speed = if fast { " [full speed]" } else { "" };
        let new_title = format!(
            "{}{}{}{speed}",
            joystick.title(),
            pointer.title(3 - joystick.port),
            session.title()
        );
        if new_title != title {
            title = new_title;
            window.set_title(&title);
        }
        window
            .update_with_buffer(&pixels, FRAME_WIDTH, timing.frame_height)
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
    session.save_media()
}

/// Starts over with other files. If that fails, the old machine runs on.
fn restart(
    session: &mut Session,
    hardware: &Hardware,
    files: &[PathBuf],
    audio: Option<&Audio>,
) -> Result<String, String> {
    // The same file may be used again, so changes must be saved first.
    session.save_media()?;
    *session = Session::start(hardware, files, &session.disks_9())?;
    if let Some(audio) = audio {
        session.c64.memory.sid.set_sample_rate(audio.sample_rate());
    }
    let names: Vec<_> = files.iter().filter_map(|file| file.file_name()).collect();
    let names: Vec<_> = names.iter().map(|name| name.to_string_lossy()).collect();
    Ok(names.join(", "))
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
