//! The Commodore 1541 disk drive: a computer with its own 6502, two VIAs, 2 KiB of RAM and
//! 16 KiB of ROM, connected through the serial bus.

mod disk;
mod via;

use crate::bus::Bus;
use crate::cpu::{Cpu, Pins};
pub use disk::{Disk, blank_d64};
use disk::{HALF_TRACKS, SYNC_BITS};
use serde::{Deserialize, Serialize};
use via::Via;

pub const ROM_SIZE: usize = 0x4000;
const DRIVE_HZ: u32 = 1_000_000;
/// Drive cycles per turn of the disk, at 300 turns a minute.
const CYCLES_PER_TURN: u32 = DRIVE_HZ / 5;
/// Track length to use when there is no disk.
const NO_DISK_BITS: usize = 50_000;
/// While a disk is being changed, nothing can be read and the light barrier of the write
/// protection notch is covered. The drive notices new disks by that.
const CHANGE_TIME: u32 = DRIVE_HZ / 2;
/// How long the stepper motor needs to move the head by half a track. An estimate: programs wait
/// for 4 ms or longer, and steps of half a millisecond don't move a real head.
const STEP_TIME: u32 = DRIVE_HZ / 500;

/// The serial bus. Any device can pull a line low; true means that one does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct SerialLines {
    pub atn: bool,
    pub clock: bool,
    pub data: bool,
}

impl SerialLines {
    /// The lines that this or another device pulls low.
    pub fn with(self, other: SerialLines) -> Self {
        SerialLines {
            atn: self.atn || other.atn,
            clock: self.clock || other.clock,
            data: self.data || other.data,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Drive {
    cpu: Cpu,
    board: Board,
    /// Left over from converting the computer's clock to the drive's.
    clock: u32,
    /// The lines the computer pulled low a cycle ago: signals take a while to arrive.
    computer: SerialLines,
    computer_hz: u32,
}

/// Everything except the CPU.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Board {
    #[serde(with = "crate::state::bytes")]
    ram: Box<[u8; 0x800]>,
    #[serde(skip, default = "blank_rom")]
    rom: Box<[u8; ROM_SIZE]>,
    /// Serial bus.
    via_1: Via,
    /// Disk controller.
    via_2: Via,
    lines: SerialLines,
    /// Two jumpers set the device number, from 8 to 11.
    jumpers: u8,

    #[serde(skip)]
    disk: Option<Disk>,
    change_delay: u32,
    half_track: usize,
    /// The signals for the stepper motor, and how long they have been the same.
    stepper: u8,
    stepper_time: u32,
    /// Head position in bits, and progress towards the next bit.
    position: usize,
    progress: u32,
    /// The last bits read, or the ones left to write.
    shift: u32,
    bit_count: u8,
    byte: u8,
    byte_ready: bool,
    /// The last value on the data bus, which stays there when nothing drives it.
    bus: u8,
}

fn blank_rom() -> Box<[u8; ROM_SIZE]> {
    Box::new([0; ROM_SIZE])
}

impl Drive {
    pub(crate) fn new(rom: Box<[u8; ROM_SIZE]>, device: u8, computer_hz: u32) -> Self {
        Drive {
            cpu: Cpu::new(),
            board: Board {
                ram: Box::new([0; 0x800]),
                rom,
                via_1: Via::new(),
                via_2: Via::new(),
                lines: SerialLines::default(),
                jumpers: device & 3,
                disk: None,
                change_delay: 0,
                // The head is usually left over the directory.
                half_track: 34,
                stepper: 0,
                stepper_time: 0,
                position: 0,
                progress: 0,
                shift: 0,
                bit_count: 0,
                byte: 0,
                byte_ready: false,
                bus: 0,
            },
            clock: 0,
            computer_hz,
            computer: SerialLines::default(),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.cpu.reset();
        self.board.via_1.reset();
        self.board.via_2.reset();
    }

    /// Takes the parts that a saved state leaves out from the drive it replaces.
    pub(crate) fn take_media(&mut self, old: &mut Drive) {
        std::mem::swap(&mut self.board.rom, &mut old.board.rom);
        self.board.disk = old.board.disk.take();
    }

    pub(crate) fn rom(&self) -> &[u8] {
        &*self.board.rom
    }

    /// Changes the disk. Returns the one that was in the drive.
    pub fn insert(&mut self, disk: Option<Disk>) -> Option<Disk> {
        self.board.change_delay = CHANGE_TIME;
        std::mem::replace(&mut self.board.disk, disk)
    }

    pub fn disk(&mut self) -> Option<&mut Disk> {
        self.board.disk.as_mut()
    }

    /// The red light on the front.
    pub fn light(&self) -> bool {
        self.board.via_2.output_b() & 0x08 != 0
    }

    pub fn motor(&self) -> bool {
        self.board.via_2.output_b() & 0x04 != 0
    }

    /// The lines the drive pulls low, given the level of ATN.
    pub(crate) fn outputs(&self, atn: bool) -> SerialLines {
        let port = self.board.via_1.output_b();
        // A gate answers ATN at once, until the program takes over.
        let acknowledge = port & 0x10 != 0;
        SerialLines {
            atn: false,
            clock: port & 0x08 != 0,
            data: port & 0x02 != 0 || acknowledge != atn,
        }
    }

    /// Runs for one cycle of the computer. `computer` has the lines that it and the other drives
    /// pull low.
    pub(crate) fn tick(&mut self, computer: SerialLines) {
        let computer = std::mem::replace(&mut self.computer, computer);
        self.clock += DRIVE_HZ;
        while self.clock >= self.computer_hz {
            self.clock -= self.computer_hz;
            let own = self.outputs(computer.atn);
            let board = &mut self.board;
            board.lines = computer.with(own);
            board.via_1.set_ca1(computer.atn, 0xFF);
            board.via_1.tick();
            board.via_2.tick();
            if board.tick_disk() {
                self.cpu.set_overflow();
            }
            let pins = Pins {
                irq: board.via_1.irq() || board.via_2.irq(),
                ..Pins::default()
            };
            self.cpu.tick(board, pins);
        }
    }
}

impl Board {
    /// Turns the disk. Returns true when a byte is complete and the CPU should be told.
    fn tick_disk(&mut self) -> bool {
        self.change_delay = self.change_delay.saturating_sub(1);
        if self.byte_ready {
            self.byte_ready = false;
            self.via_2.set_ca1(true, self.byte);
        }
        let port = self.via_2.output_b();
        // The stepper motor only has power while the disk turns.
        if self.stepper != port & 7 {
            self.stepper = port & 7;
            self.stepper_time = 0;
        } else if port & 4 != 0 && self.stepper_time < STEP_TIME {
            self.stepper_time += 1;
            if self.stepper_time == STEP_TIME {
                self.move_head(port as usize & 3);
            }
        }
        if port & 0x04 == 0 {
            return false;
        }

        let present = self.change_delay == 0;
        let length = match &self.disk {
            Some(disk) if present => disk.length(self.half_track),
            _ => NO_DISK_BITS,
        };
        self.progress += length as u32;
        if self.progress < CYCLES_PER_TURN {
            return false;
        }
        self.progress -= CYCLES_PER_TURN;
        self.position = (self.position + 1) % length;

        let reading = self.via_2.cb2();
        let disk = self.disk.as_mut().filter(|_| present);
        if reading {
            let bit = disk.is_some_and(|disk| disk.bit(self.half_track, self.position));
            self.shift = self.shift << 1 | bit as u32;
            if self.in_sync() {
                self.bit_count = 0;
                return false;
            }
        } else {
            if let Some(disk) = disk
                && !disk.write_protected
            {
                disk.set_bit(self.half_track, self.position, self.shift & 0x80 != 0);
            }
            self.shift <<= 1;
        }
        self.bit_count += 1;
        if self.bit_count < 8 {
            return false;
        }
        self.bit_count = 0;
        self.byte = self.shift as u8;
        if !reading {
            self.shift = self.via_2.output_a() as u32;
        }
        // The program can switch the signal off.
        if self.via_2.ca2() {
            self.byte_ready = true;
            self.via_2.set_ca1(false, self.byte);
        }
        self.via_2.ca2()
    }

    /// One of the stepper motor's four coils pulls the head to the nearest half track that belongs
    /// to it.
    fn move_head(&mut self, coil: usize) {
        let old = self.half_track;
        match coil.wrapping_sub(old) & 3 {
            1 => self.half_track = (old + 1).min(HALF_TRACKS - 1),
            3 => self.half_track = old.saturating_sub(1),
            // It is there already, or is pulled equally from both sides.
            _ => {}
        }
        // The disk keeps its angle, but tracks differ in length.
        let length = |track| {
            self.disk
                .as_ref()
                .map_or(NO_DISK_BITS, |disk| disk.length(track))
        };
        self.position = self.position * length(self.half_track) / length(old);
    }

    fn in_sync(&self) -> bool {
        let mask = (1 << SYNC_BITS) - 1;
        self.via_2.cb2() && self.shift & mask == mask
    }

    /// Levels on VIA 1's port B. The bus inputs are inverted.
    fn serial_pins(&self) -> u8 {
        let output = self.via_1.output_b();
        output & 0x1A
            | self.lines.data as u8
            | (self.lines.clock as u8) << 2
            | self.jumpers << 5
            | (self.lines.atn as u8) << 7
    }

    fn disk_pins(&self) -> u8 {
        let writable =
            self.change_delay == 0 && self.disk.as_ref().is_none_or(|disk| !disk.write_protected);
        self.via_2.output_b() & 0x6F | (writable as u8) << 4 | (!self.in_sync() as u8) << 7
    }
}

impl Bus for Board {
    fn read(&mut self, addr: u16) -> u8 {
        self.bus = if addr & 0x8000 != 0 {
            self.rom[addr as usize % ROM_SIZE]
        } else {
            match addr & 0x1C00 {
                0x0000 | 0x0400 => self.ram[addr as usize & 0x7FF],
                0x1800 => {
                    let pins = self.serial_pins();
                    self.via_1.read(addr as u8, 0xFF, pins)
                }
                0x1C00 => {
                    let pins = self.disk_pins();
                    self.via_2.read(addr as u8, self.byte, pins)
                }
                _ => self.bus,
            }
        };
        self.bus
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.bus = value;
        if addr & 0x8000 != 0 {
            return;
        }
        match addr & 0x1C00 {
            0x0000 | 0x0400 => self.ram[addr as usize & 0x7FF] = value,
            0x1800 => self.via_1.write(addr as u8, value),
            0x1C00 => self.via_2.write(addr as u8, value),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOTOR: u8 = 4;

    /// Gives the stepper motor a signal for some time, and returns the head's half track.
    fn step(drive: &mut Drive, port: u8, cycles: u32) -> usize {
        drive.board.write(0x1C02, 0x6F);
        drive.board.write(0x1C00, port);
        (0..cycles).for_each(|_| {
            drive.board.tick_disk();
        });
        drive.board.half_track
    }

    #[test]
    fn the_head_needs_time_to_move() {
        let mut drive = Drive::new(blank_rom(), 8, DRIVE_HZ);
        assert_eq!(step(&mut drive, MOTOR | 2, 5000), 34);
        assert_eq!(step(&mut drive, MOTOR | 3, 5000), 35);
        assert_eq!(step(&mut drive, MOTOR, 5000), 36);
        assert_eq!(step(&mut drive, MOTOR | 3, 5000), 35);
        // Too fast: it is back where it was before it could move.
        for coil in [2, 1, 0, 3] {
            assert_eq!(step(&mut drive, MOTOR | coil, 500), 35);
        }
        assert_eq!(step(&mut drive, MOTOR | 3, 5000), 35);
        // The opposite coil pulls from both sides, and without the motor nothing pulls.
        assert_eq!(step(&mut drive, MOTOR | 1, 5000), 35);
        assert_eq!(step(&mut drive, 2, 5000), 35);
        assert_eq!(step(&mut drive, MOTOR | 2, 5000), 34);
    }
}
