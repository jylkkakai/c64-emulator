//! The assembled computer.

use crate::bus::Bus;
use crate::cartridge::Cartridge;
use crate::cia::CiaModel;
use crate::cpu::{Cpu, Pins};
use crate::drive::{Disk, Drive, ROM_SIZE};
use crate::keyboard::Key;
use crate::memory::{Memory, Roms};
use crate::sid::SidModel;
use crate::tape::Tape;
use crate::vic::{Timing, VicModel};
use serde::{Deserialize, Serialize};

/// Where BASIC programs are loaded.
const BASIC_START: u16 = 0x0801;

#[derive(Serialize, Deserialize)]
pub struct C64 {
    pub cpu: Cpu,
    pub memory: Memory,
    chips: Chips,
}

/// The versions of the chips, which changed over the years.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Chips {
    pub cia: CiaModel,
    pub vic: VicModel,
    pub sid: SidModel,
}

impl Chips {
    /// The original C64, for Europe (PAL).
    pub const C64: Chips = Chips {
        cia: CiaModel::Mos6526,
        vic: VicModel::Mos6569,
        sid: SidModel::Mos6581,
    };
    /// The later model with the flat case.
    pub const C64C: Chips = Chips {
        cia: CiaModel::Mos6526A,
        vic: VicModel::Mos8565,
        sid: SidModel::Mos8580,
    };

    /// The same machine for North America (NTSC).
    pub fn ntsc(mut self) -> Self {
        self.vic = match self.vic {
            VicModel::Mos6569 => VicModel::Mos6567R8,
            VicModel::Mos8565 => VicModel::Mos8562,
            ntsc => ntsc,
        };
        self
    }

    pub fn timing(self) -> &'static Timing {
        self.vic.timing()
    }
}

impl C64 {
    pub fn new(roms: Roms, cartridge: Option<Cartridge>, chips: Chips) -> Self {
        C64 {
            cpu: Cpu::new(),
            memory: Memory::new(roms, cartridge, chips),
            chips,
        }
    }

    pub fn reset(&mut self) {
        self.cpu.reset();
        self.memory.reset(self.chips);
    }

    /// Connects a 1541. The first is device 8, the next 9, and so on up to 11.
    pub fn connect_drive(&mut self, rom: Box<[u8; ROM_SIZE]>) {
        let device = 8 + self.memory.drives.len() as u8;
        assert!(device < 12, "there are only four device numbers");
        let drive = Drive::new(rom, device, self.chips.timing().clock_hz);
        self.memory.drives.push(drive);
    }

    pub fn chips(&self) -> Chips {
        self.chips
    }

    /// Cycles run since power-on.
    pub fn cycle(&self) -> u64 {
        self.memory.cycle
    }

    /// Runs one clock cycle.
    pub fn tick(&mut self) {
        let memory = &mut self.memory;
        memory.tick_chips(self.cpu.registers().pc);
        let pins = Pins {
            irq: memory.cia1.irq() || memory.vic.irq(),
            nmi: memory.cia2.irq()
                || memory.restore_key
                || memory.cartridge.as_ref().is_some_and(Cartridge::nmi),
            rdy: memory.vic.bus_available(),
        };
        self.cpu.tick(memory, pins);
        memory.cycle += 1;
    }

    /// Runs until the picture is complete.
    pub fn run_frame(&mut self) {
        let current = self.memory.vic.frames();
        while self.memory.vic.frames() == current {
            self.tick();
        }
    }

    /// The last complete picture: one colour number (0-15) per pixel, in rows of
    /// [`FRAME_WIDTH`](crate::video::FRAME_WIDTH).
    pub fn frame(&self) -> &[u8] {
        self.memory.vic.frame()
    }

    /// The text screen as 25 lines, assuming the capitals and graphics character set.
    /// Anything outside ASCII becomes '~'.
    pub fn screen_text(&self) -> String {
        let start = self.memory.screen_address() as usize;
        let mut text = String::new();
        for row in self.memory.ram[start..start + 1000].chunks(40) {
            let line: String = row
                .iter()
                .map(|code| match code & 0x7F {
                    0 => '@',
                    c @ 1..=26 => (c + b'A' - 1) as char,
                    27 => '[',
                    29 => ']',
                    c @ 32..=63 => c as char,
                    _ => '~',
                })
                .collect();
            text.push_str(line.trim_end());
            text.push('\n');
        }
        text
    }

    /// Puts a .prg file (load address, then data) in memory, like LOAD "...",8,1. Returns what
    /// to type to start it. BASIC must be ready for input.
    pub fn load_prg(&mut self, prg: &[u8]) -> Result<String, String> {
        let [low, high, data @ ..] = prg else {
            return Err("too short for a .prg file".into());
        };
        let start = u16::from_le_bytes([*low, *high]);
        let end = start as usize + data.len();
        if end > 0x10000 {
            return Err(format!("{} bytes don't fit at {start:04X}", data.len()));
        }
        self.memory.ram[start as usize..end].copy_from_slice(data);
        let [low, high] = (end as u16).to_le_bytes();
        // End of the loaded file, as the KERNAL leaves it.
        self.memory.ram[0xAE..0xB0].copy_from_slice(&[low, high]);
        if start != BASIC_START {
            return Ok(format!("sys{start}\n"));
        }
        // BASIC's variables, arrays and free memory start after the program.
        self.memory.ram[0x2D..0x33].copy_from_slice(&[low, high, low, high, low, high]);
        Ok("run\n".into())
    }

    /// Waits for BASIC to start if it hasn't yet, then loads a .prg file and starts it.
    pub fn start_prg(&mut self, prg: &[u8]) -> Result<(), String> {
        self.wait_for_basic()?;
        let command = self.load_prg(prg)?;
        self.type_text(&command);
        Ok(())
    }

    /// Waits for BASIC to start if it hasn't yet, then inserts a disk and types the commands
    /// to load and run its first program. Loading then takes a while.
    pub fn start_disk(&mut self, disk: Disk) -> Result<(), String> {
        let drive = self.memory.drives.first_mut().ok_or("no disk drive")?;
        drive.insert(Some(disk));
        self.wait_for_basic()?;
        self.type_text("load\"*\",8,1\n");
        self.queue_run();
        Ok(())
    }

    /// Waits for BASIC to start if it hasn't yet, then loads and runs the first program on a
    /// tape. Loading then takes minutes.
    pub fn start_tape(&mut self, tape: Tape) -> Result<(), String> {
        self.memory.datasette.insert(Some(tape));
        self.wait_for_basic()?;
        self.type_text("load\n");
        self.queue_run();
        self.memory.datasette.set_playing(true);
        Ok(())
    }

    /// Types RUN ahead: the keyboard buffer keeps it until loading is done.
    fn queue_run(&mut self) {
        const COMMAND: &[u8] = b"RUN\r";
        self.memory.ram[0x277..][..COMMAND.len()].copy_from_slice(COMMAND);
        self.memory.ram[0xC6] = COMMAND.len() as u8;
    }

    fn wait_for_basic(&mut self) -> Result<(), String> {
        // Starting up takes about 2.5 seconds, or 125 frames.
        for _ in 0..500 {
            if self.screen_text().contains("READY.") {
                return Ok(());
            }
            self.run_frame();
        }
        Err("BASIC didn't start".into())
    }

    /// Types text by pressing keys, two frames down and two frames up each. Characters the
    /// keyboard doesn't have are skipped.
    pub fn type_text(&mut self, text: &str) {
        for (key, shift) in text.chars().filter_map(Key::for_char) {
            for pressed in [true, false] {
                self.memory
                    .keyboard
                    .set_key(Key::LeftShift, shift && pressed);
                self.memory.keyboard.set_key(key, pressed);
                self.run_frame();
                self.run_frame();
            }
        }
    }

    /// Reads as the CPU would, including any side effects.
    pub fn peek(&mut self, addr: u16) -> u8 {
        self.memory.read(addr)
    }
}
