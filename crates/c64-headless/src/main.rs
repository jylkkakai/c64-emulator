//! Runs a program without a window, then prints registers, memory or a trace. For now the
//! machine is only a CPU with 64 KiB of RAM.

use c64_core::bus::{Bus, FlatRam};
use c64_core::cpu::{Cpu, FLAG_I, Pins, Registers};
use std::io::{BufWriter, Write};
use std::process::ExitCode;

const USAGE: &str = "\
Usage: c64-headless [options]
  --load FILE@ADDR   load a raw binary at a hex address (repeatable)
  --pc ADDR          start at a hex address instead of the reset vector
  --cycles N         stop after N cycles (default 1000000)
  --until-trap       also stop when an instruction jumps to itself
  --trace            print registers before each instruction
  --dump FROM-TO     print memory afterwards, hex and inclusive (repeatable)";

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

fn main() -> ExitCode {
    let mut out = BufWriter::new(std::io::stdout().lock());
    let result = parse(std::env::args().skip(1))
        .map_err(|e| format!("{e}\n{USAGE}"))
        .and_then(|options| run(options, &mut out));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
