//! Runs without a window. `c64-headless c64` boots the whole machine; without `c64` it is only a
//! CPU with 64 KiB of RAM, for low-level tests.

use c64_core::bus::{Bus, FlatRam};
use c64_core::cartridge::Cartridge;
use c64_core::cia::CiaModel;
use c64_core::cpu::{Cpu, FLAG_I, Pins, Registers};
use c64_core::drive::Disk;
use c64_core::keyboard::joystick;
use c64_core::machine::{C64, Chips};
use c64_core::tape::Tape;
use c64_core::vic::VicModel;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
Usage: c64-headless [options]          run a program on a bare CPU
       c64-headless c64 [c64 options]  run the whole machine

Options:
  --load FILE@ADDR   load a raw binary at a hex address (repeatable)
  --pc ADDR          start at a hex address instead of the reset vector
  --cycles N         stop after N cycles (default 1000000)
  --until-trap       also stop when an instruction jumps to itself
  --trace            print registers before each instruction
  --dump FROM-TO     print memory afterwards, hex and inclusive (repeatable)

C64 options, carried out in the order given:
  --roms FOLDER      ROM images (default roms, or roms/open if that has none)
  --c64c             use the chips of the later C64C
  --ntsc             be a North American machine
  --old-ntsc         be one of the first few of those, with 262 lines
  --new-cia          use the later 6526A chips
  --cartridge FILE   start with a .crt file plugged in
  --frames N         run N frames; 50 are about a second
  --load FILE        wait for BASIC, then load a .prg, .t64, .tap or .d64/.g64
                     file and start it
  --disk FILE        put a .d64/.g64 file in the drive
  --drive9 FILE      connect a second drive, with a .d64/.g64 file in it
  --freeze           press the cartridge's freeze button
  --joystick SWITCHES  hold joystick 2 from now on: any of UDLRF, or - to let go
  --paddles X,Y      turn the paddles in port 1, from 0 (right) to 255 (left)
  --type TEXT        type on the keyboard; \\n is RETURN
  --text             print the text screen
  --dump FROM-TO     print RAM, hex and inclusive
  --screenshot FILE  save the picture as a PNG
  --save-state FILE  save the machine's state
  --load-state FILE  continue from a saved state
  --wav FILE         record the sound from here to the end";

const SAMPLE_RATE: u32 = 48_000;

struct Options {
    loads: Vec<(String, u16)>,
    pc: Option<u16>,
    cycles: u64,
    until_trap: bool,
    trace: bool,
    dumps: Vec<(u16, u16)>,
}

fn hex(text: &str) -> Result<u16, String> {
    let digits = text.trim_start_matches('$').trim_start_matches("0x");
    u16::from_str_radix(digits, 16).map_err(|_| format!("'{text}' is not a 16-bit hex number"))
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        loads: Vec::new(),
        pc: None,
        cycles: 1_000_000,
        until_trap: false,
        trace: false,
        dumps: Vec::new(),
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--load" => {
                let value = value()?;
                let (file, addr) = value.rsplit_once('@').ok_or("--load needs FILE@ADDR")?;
                options.loads.push((file.to_string(), hex(addr)?));
            }
            "--pc" => options.pc = Some(hex(&value()?)?),
            "--cycles" => {
                let value = value()?;
                options.cycles = value
                    .parse()
                    .map_err(|_| format!("bad cycle count '{value}'"))?;
            }
            "--until-trap" => options.until_trap = true,
            "--trace" => options.trace = true,
            "--dump" => {
                let value = value()?;
                let (from, to) = value.split_once('-').ok_or("--dump needs FROM-TO")?;
                options.dumps.push((hex(from)?, hex(to)?));
            }
            _ => return Err(format!("unknown option '{arg}'")),
        }
    }
    Ok(options)
}

fn describe(regs: Registers) -> String {
    let Registers { pc, a, x, y, sp, p } = regs;
    format!("PC={pc:04X} A={a:02X} X={x:02X} Y={y:02X} SP={sp:02X} P={p:02X}")
}

fn run(options: Options, out: &mut impl Write) -> Result<(), String> {
    let mut ram = FlatRam::new();
    for (file, addr) in &options.loads {
        let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
        let start = *addr as usize;
        ram.0
            .get_mut(start..start + data.len())
            .ok_or(format!("{file} doesn't fit at {addr:04X}"))?
            .copy_from_slice(&data);
    }

    let mut cpu = Cpu::new();
    if let Some(pc) = options.pc {
        cpu.set_registers(Registers {
            pc,
            a: 0,
            x: 0,
            y: 0,
            sp: 0xFF,
            p: FLAG_I,
        });
    }

    let io = |e: std::io::Error| e.to_string();
    let mut previous_pc = None;
    let mut cycle = 0;
    let mut reason = "cycle limit";
    while cycle < options.cycles {
        if cpu.is_jammed() {
            reason = "CPU jammed";
            break;
        }
        if cpu.at_instruction_start() {
            let regs = cpu.registers();
            if options.until_trap && previous_pc == Some(regs.pc) {
                reason = "trap";
                break;
            }
            previous_pc = Some(regs.pc);
            if options.trace {
                writeln!(out, "{cycle:>10} {}", describe(regs)).map_err(io)?;
            }
        }
        cpu.tick(&mut ram, Pins::default());
        cycle += 1;
    }

    writeln!(out, "Stopped after {cycle} cycles: {reason}").map_err(io)?;
    writeln!(out, "{}", describe(cpu.registers())).map_err(io)?;
    for (from, to) in options.dumps {
        let addrs: Vec<u16> = (from..=to).collect();
        for row in addrs.chunks(16) {
            let bytes: Vec<String> = row
                .iter()
                .map(|&a| format!("{:02X}", ram.read(a)))
                .collect();
            writeln!(out, "{:04X}: {}", row[0], bytes.join(" ")).map_err(io)?;
        }
    }
    out.flush().map_err(io)
}

fn read_disk(file: &str) -> Result<Disk, String> {
    let data = std::fs::read(file).map_err(|e| format!("{file}: {e}"))?;
    Disk::from_image(&data).map_err(|e| format!("{file}: {e}"))
}

fn run_c64(args: Vec<String>, out: &mut impl Write) -> Result<(), String> {
    let mut steps = Vec::new();
    let mut folder = c64_files::default_rom_folder();
    let mut chips = Chips::C64;
    let mut ntsc = false;
    let mut cartridge = None;
    let mut drive_9 = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = match arg.as_str() {
            "--text" | "--new-cia" | "--c64c" | "--ntsc" | "--old-ntsc" | "--freeze" => {
                String::new()
            }
            "--cartridge" | "--disk" | "--drive9" | "--wav" | "--roms" | "--dump"
            | "--joystick" | "--paddles" | "--load" | "--frames" | "--type" | "--screenshot"
            | "--save-state" | "--load-state" => {
                args.next().ok_or(format!("{arg} needs a value"))?
            }
            _ => return Err(format!("unknown option '{arg}'\n{USAGE}")),
        };
        if arg == "--roms" {
            folder = PathBuf::from(value);
        } else if arg == "--cartridge" {
            let error = |e: String| format!("{value}: {e}");
            let data = std::fs::read(&value).map_err(|e| error(e.to_string()))?;
            cartridge = Some(Cartridge::from_crt(&data).map_err(error)?);
        } else if arg == "--drive9" {
            drive_9 = Some(value);
        } else if arg == "--new-cia" {
            chips.cia = CiaModel::Mos6526A;
        } else if arg == "--ntsc" {
            ntsc = true;
        } else if arg == "--old-ntsc" {
            chips.vic = VicModel::Mos6567R56A;
        } else if arg == "--c64c" {
            chips = Chips::C64C;
        } else {
            steps.push((arg, value));
        }
    }
    if ntsc {
        chips = chips.ntsc();
    }
    let mut c64 = C64::new(c64_files::load_roms(&folder)?, cartridge, chips);
    let drive_rom = c64_files::load_drive_rom(&folder)?;
    if let Some(rom) = &drive_rom {
        c64.connect_drive(rom.clone());
    }
    if let Some(file) = drive_9 {
        c64.connect_drive(drive_rom.ok_or("no drive ROM")?);
        c64.memory.drives[1].insert(Some(read_disk(&file)?));
    }
    let mut recording = None;
    for (step, value) in steps {
        match step.as_str() {
            "--frames" => {
                let frames: u32 = value
                    .parse()
                    .map_err(|_| format!("bad frame count '{value}'"))?;
                (0..frames).for_each(|_| c64.run_frame());
            }
            "--load" => {
                let error = |e: String| format!("{value}: {e}");
                let data = std::fs::read(&value).map_err(|e| error(e.to_string()))?;
                let name = value.to_lowercase();
                if name.ends_with(".tap") {
                    let tape = Tape::from_image(&data).map_err(error)?;
                    c64.start_tape(tape).map_err(error)?;
                } else if name.ends_with(".t64") {
                    let prg = c64_files::prg_from_t64(&data).map_err(error)?;
                    c64.start_prg(&prg).map_err(error)?;
                } else if name.ends_with("64") {
                    let disk = Disk::from_image(&data).map_err(error)?;
                    c64.start_disk(disk).map_err(error)?;
                } else {
                    c64.start_prg(&data).map_err(error)?;
                }
            }
            "--disk" => {
                let drive = c64.memory.drives.first_mut().ok_or("no drive ROM")?;
                drive.insert(Some(read_disk(&value)?));
            }
            "--save-state" => {
                std::fs::write(&value, c64.save_state("")).map_err(|e| format!("{value}: {e}"))?;
            }
            "--load-state" => {
                let data = std::fs::read(&value).map_err(|e| format!("{value}: {e}"))?;
                c64.load_state(&data).map_err(|e| format!("{value}: {e}"))?;
            }
            "--freeze" => {
                let cartridge = c64.memory.cartridge.as_mut();
                cartridge.ok_or("no cartridge")?.freeze();
            }
            "--joystick" => {
                let switches = value.chars().try_fold(0, |sum, c| {
                    Ok(sum
                        | match c {
                            'U' => joystick::UP,
                            'D' => joystick::DOWN,
                            'L' => joystick::LEFT,
                            'R' => joystick::RIGHT,
                            'F' => joystick::FIRE,
                            '-' => 0,
                            _ => return Err(format!("'{c}' is not one of UDLRF-")),
                        })
                })?;
                c64.memory.keyboard.set_joystick(2, switches);
            }
            "--paddles" => {
                let values = value
                    .split_once(',')
                    .and_then(|(x, y)| Some([x.parse().ok()?, y.parse().ok()?]))
                    .ok_or("--paddles needs two numbers from 0 to 255, such as 100,200")?;
                c64.memory.pots.set(1, values);
            }
            "--type" => c64.type_text(&value.replace("\\n", "\n")),
            "--dump" => {
                let (from, to) = value.split_once('-').ok_or("--dump needs FROM-TO")?;
                let addrs: Vec<u16> = (hex(from)?..=hex(to)?).collect();
                for row in addrs.chunks(16) {
                    let bytes: Vec<String> = row
                        .iter()
                        .map(|&a| format!("{:02X}", c64.memory.ram[a as usize]))
                        .collect();
                    writeln!(out, "{:04X}: {}", row[0], bytes.join(" "))
                        .map_err(|e| e.to_string())?;
                }
            }
            "--wav" => {
                c64.memory.sid.set_sample_rate(SAMPLE_RATE as f64);
                recording = Some(PathBuf::from(value));
            }
            "--text" => write!(out, "{}", c64.screen_text()).map_err(|e| e.to_string())?,
            _ => c64_files::save_png(&PathBuf::from(value), c64.frame())?,
        }
    }
    if let Some(path) = recording {
        c64_files::save_wav(&path, SAMPLE_RATE, &c64.memory.sid.take_samples())?;
    }
    out.flush().map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let mut out = BufWriter::new(std::io::stdout().lock());
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let result = if args.first().is_some_and(|a| a == "c64") {
        run_c64(args.split_off(1), &mut out)
    } else {
        parse(args.into_iter())
            .map_err(|e| format!("{e}\n{USAGE}"))
            .and_then(|options| run(options, &mut out))
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
