//! The emulator in a window.

mod audio;
mod disks;
mod joystick;
mod keys;

use audio::Audio;
use c64_core::cia::CiaModel;
use c64_core::machine::{C64, CLOCK_HZ, CYCLES_PER_LINE, LINES};
use c64_core::video::{FRAME_HEIGHT, FRAME_WIDTH, PALETTE};
use disks::Disks;
use joystick::Joystick;
use minifb::{Key, KeyRepeat, ScaleMode, Window, WindowOptions};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: c64 [--roms FOLDER] [PROGRAM.prg | DISK.d64 | DISK.g64 ...]";

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut folder = c64_files::default_rom_folder();
    let mut program: Option<PathBuf> = None;
    let mut disks = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--roms" => folder = PathBuf::from(args.next().ok_or(USAGE)?),
            option if option.starts_with('-') => return Err(USAGE.into()),
            file if is_disk(file) => disks.push(PathBuf::from(file)),
            file if program.is_none() => program = Some(PathBuf::from(file)),
            _ => return Err(USAGE.into()),
        }
    }
    let mut c64 = C64::new(c64_files::load_roms(&folder)?, None, CiaModel::Mos6526);
    if let Some(rom) = c64_files::load_drive_rom(&folder)? {
        c64.connect_drive(rom);
    } else if !disks.is_empty() {
        return Err(format!(
            "Disks need the drive's ROM, dos1541.bin, in {}",
            folder.display()
        ));
    }
    let mut disks = Disks::new(disks);
    let disk = disks.load()?;
    if let Some(file) = program {
        if let (Some(drive), Some(disk)) = (&mut c64.memory.drive, disk) {
            drive.insert(Some(disk));
        }
        let name = file.display();
        let prg = std::fs::read(&file).map_err(|e| format!("{name}: {e}"))?;
        c64.start_prg(&prg).map_err(|e| format!("{name}: {e}"))?;
    } else if let Some(disk) = disk {
        c64.start_disk(disk)?;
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
    let mut window = Window::new("C64", FRAME_WIDTH * 2, FRAME_HEIGHT * 2, options)
        .map_err(|e| e.to_string())?;
    window.set_target_fps(0);

    let frame_time =
        Duration::from_secs_f64(CYCLES_PER_LINE as f64 * LINES as f64 / CLOCK_HZ as f64);
    let mut next_frame = Instant::now();
    let mut pixels = vec![0; FRAME_WIDTH * FRAME_HEIGHT];
    let mut title = String::new();
    while window.is_open() {
        if window.is_key_pressed(Key::F12, KeyRepeat::No) {
            c64.reset();
        }
        joystick.change_settings(&window);
        let mut light = "";
        if let Some(drive) = &mut c64.memory.drive {
            if window.is_key_pressed(Key::PageDown, KeyRepeat::No)
                && let Err(message) = disks.next(drive)
            {
                eprintln!("{message}");
            }
            if drive.light() {
                light = " [disk]";
            }
        }
        let new_title = format!("{}{}{light}", joystick.title(), disks.title());
        if new_title != title {
            title = new_title;
            window.set_title(&title);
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
    match &mut c64.memory.drive {
        Some(drive) => disks.save(drive),
        None => Ok(()),
    }
}

fn is_disk(file: &str) -> bool {
    let file = file.to_lowercase();
    file.ends_with(".d64") || file.ends_with(".g64")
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
