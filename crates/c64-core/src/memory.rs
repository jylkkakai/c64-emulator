//! Memory banking: the 6510's I/O port, the PLA, and everything on the CPU's bus.

use crate::bus::Bus;
use crate::cartridge::{Cartridge, IoPage};
use crate::cia::Cia;
use crate::drive::{Drive, SerialLines};
use crate::keyboard::Keyboard;
use crate::machine::Chips;
use crate::pots::Pots;
use crate::sid::Sid;
use crate::tape::Datasette;
use crate::vic::{Vic, VicBus};
use serde::{Deserialize, Serialize};

pub const LORAM: u8 = 0x01;
pub const HIRAM: u8 = 0x02;
pub const CHAREN: u8 = 0x04;

/// How often the SID measures the paddle inputs.
const POT_CYCLES: u64 = 512;

/// System ROM images.
#[derive(Clone)]
pub struct Roms {
    pub basic: Box<[u8; 0x2000]>,
    pub kernal: Box<[u8; 0x2000]>,
    pub character: Box<[u8; 0x1000]>,
}

impl Roms {
    fn blank() -> Self {
        Roms {
            basic: Box::new([0; 0x2000]),
            kernal: Box::new([0; 0x2000]),
            character: Box::new([0; 0x1000]),
        }
    }
}

/// What the PLA selects for an address.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    Ram,
    Basic,
    Kernal,
    Character,
    Io,
    RomL,
    RomH,
    /// Nothing answers.
    Open,
}

/// The PLA's decision for a CPU read. `port` holds the levels of LORAM, HIRAM and CHAREN;
/// `exrom` and `game` are the cartridge lines, true when no cartridge pulls them low.
pub fn decode(addr: u16, port: u8, exrom: bool, game: bool) -> Area {
    let loram = port & LORAM != 0;
    let hiram = port & HIRAM != 0;
    let charen = port & CHAREN != 0;

    if exrom && !game {
        return match addr >> 12 {
            0x0 => Area::Ram,
            0x8 | 0x9 => Area::RomL,
            0xD => Area::Io,
            0xE | 0xF => Area::RomH,
            _ => Area::Open,
        };
    }
    match addr >> 12 {
        0x8 | 0x9 if loram && hiram && !exrom => Area::RomL,
        0xA | 0xB if hiram && !game => Area::RomH,
        0xA | 0xB if hiram && loram => Area::Basic,
        0xD if !hiram && !loram => Area::Ram,
        0xD if charen => Area::Io,
        // With a 16K cartridge, LORAM alone doesn't bring in the character ROM.
        0xD if !hiram && !game => Area::Ram,
        0xD => Area::Character,
        0xE | 0xF if hiram => Area::Kernal,
        _ => Area::Ram,
    }
}

/// The 6510's I/O port at addresses 0 and 1.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct CpuPort {
    ddr: u8,
    data: u8,
    /// Charge left on the unconnected pins after they stop being outputs.
    floating: u8,
    /// Cycle at which each floating pin has discharged.
    fades_at: [u64; 8],
}

impl CpuPort {
    /// Pins with nothing attached: 3 is the cassette output, 6 and 7 aren't bonded out.
    const FLOATING: u8 = 0xC8;
    /// LORAM, HIRAM and CHAREN have pull-ups, and so does cassette sense, which a key on the
    /// tape recorder pulls low.
    /// Bit 5, cassette motor, is pulled low instead.
    const PULLED_UP: u8 = 0x17;
    /// About a third of a second. Real chips vary a lot with temperature.
    const FADE_CYCLES: u64 = 350_000;

    fn new() -> Self {
        CpuPort {
            ddr: 0,
            data: 0,
            floating: 0,
            fades_at: [0; 8],
        }
    }

    fn write_ddr(&mut self, value: u8, now: u64) {
        let released = self.ddr & !value & Self::FLOATING;
        self.floating = self.floating & !released | self.data & released;
        for (bit, fades_at) in self.fades_at.iter_mut().enumerate() {
            if released & 1 << bit != 0 {
                *fades_at = now + Self::FADE_CYCLES;
            }
        }
        self.ddr = value;
    }

    /// `tape_key` tells whether a key on the tape recorder is down.
    fn read_data(&self, now: u64, tape_key: bool) -> u8 {
        let mut inputs = Self::PULLED_UP;
        if tape_key {
            inputs &= !0x10;
        }
        for (bit, &fades_at) in self.fades_at.iter().enumerate() {
            if now < fades_at {
                inputs |= self.floating & 1 << bit;
            }
        }
        self.data & self.ddr | inputs & !self.ddr
    }

    /// Levels of LORAM, HIRAM and CHAREN.
    fn banking(&self) -> u8 {
        (self.data | !self.ddr) & 0x07
    }
}

/// Everything the CPU can reach.
#[derive(Serialize, Deserialize)]
pub struct Memory {
    #[serde(with = "crate::state::bytes")]
    pub ram: Box<[u8; 0x10000]>,
    pub keyboard: Keyboard,
    pub pots: Pots,
    /// The RESTORE key, which is wired to the NMI line instead of the matrix.
    pub restore_key: bool,
    pub cia1: Cia,
    pub cia2: Cia,
    pub sid: Sid,
    /// Disk drives, with device numbers from 8.
    pub drives: Vec<Drive>,
    pub datasette: Datasette,
    pub(crate) vic: Vic,
    pub(crate) cycle: u64,
    pub cartridge: Option<Cartridge>,
    /// Writes by the CPU without a read in between. Only interrupts make three.
    writes_in_a_row: u8,
    #[serde(skip, default = "Roms::blank")]
    pub(crate) roms: Roms,
    #[serde(with = "crate::state::bytes")]
    color_ram: Box<[u8; 0x400]>,
    port: CpuPort,
    /// Last value written to $D7FF. Nothing is there on a real C64, but the VICE test programs
    /// report their result through it.
    pub debug_register: Option<u8>,
}

fn cias(chips: Chips) -> [Cia; 2] {
    let timing = chips.timing();
    let mains_period = timing.clock_hz / timing.mains_hz;
    [(); 2].map(|()| Cia::new(chips.cia, mains_period))
}

impl Memory {
    pub(crate) fn new(roms: Roms, cartridge: Option<Cartridge>, chips: Chips) -> Self {
        let [cia1, cia2] = cias(chips);
        Memory {
            ram: Box::new([0; 0x10000]),
            keyboard: Keyboard::default(),
            pots: Pots::default(),
            restore_key: false,
            cia1,
            cia2,
            sid: Sid::new(chips.sid, chips.timing().clock_hz),
            drives: Vec::new(),
            datasette: Datasette::default(),
            vic: Vic::new(chips.vic),
            cycle: 0,
            cartridge,
            writes_in_a_row: 0,
            roms,
            color_ram: Box::new([0; 0x400]),
            port: CpuPort::new(),
            debug_register: None,
        }
    }

    /// The RESET line: RAM keeps its contents, everything else starts over.
    pub(crate) fn reset(&mut self, chips: Chips) {
        [self.cia1, self.cia2] = cias(chips);
        self.sid.reset();
        for drive in &mut self.drives {
            drive.reset();
        }
        if let Some(cartridge) = &mut self.cartridge {
            cartridge.reset();
        }
        self.vic = Vic::new(chips.vic);
        self.port = CpuPort::new();
    }

    /// Runs the chips, but not the CPU, for one cycle.
    pub(crate) fn tick_chips(&mut self, pc: u16) {
        self.update_light_pen();
        if self.datasette.tick(self.tape_motor(), self.tape_output()) {
            self.cia1.trigger_flag();
        }
        self.cia1.tick();
        self.cia2.tick();
        if self.cycle.is_multiple_of(POT_CYCLES) {
            let port_a = self.port_lines().0;
            self.sid.set_pots(self.pots.measure(port_a));
        }
        self.sid.tick();
        for n in 0..self.drives.len() {
            let lines = self.serial_lines(Some(n));
            self.drives[n].tick(lines);
        }
        let bank = self.vic_bank();
        let (mut ultimax, mut ultimax_rom) = (false, None);
        if let Some(cartridge) = &mut self.cartridge {
            cartridge.tick();
            ultimax = is_ultimax(cartridge);
            if ultimax {
                ultimax_rom = cartridge.high_rom();
            }
        }
        self.vic.tick(&VicBus {
            ram: &self.ram,
            character: &self.roms.character,
            color_ram: &self.color_ram,
            bank,
            ultimax,
            ultimax_rom,
            cpu_data: self.ram[pc as usize],
        });
    }

    /// Whether the computer has switched on the tape's motor.
    pub fn tape_motor(&self) -> bool {
        self.port.ddr & !self.port.data & 0x20 != 0
    }

    /// The level of the signal that a tape records.
    fn tape_output(&self) -> bool {
        self.port.ddr & self.port.data & 0x08 != 0
    }

    /// The light pen input is the fire button line of joystick port 1.
    fn update_light_pen(&mut self) {
        let level = self.port_lines().1 & 0x10 != 0;
        self.vic.set_light_pen(level);
    }

    /// Levels on CIA 1's ports, with the keyboard and joysticks.
    fn port_lines(&self) -> (u8, u8) {
        self.keyboard
            .lines(self.cia1.output_a(), self.cia1.output_b())
    }

    /// The serial bus lines the computer pulls low.
    fn serial_outputs(&self) -> SerialLines {
        let port = self.cia2.output_a();
        SerialLines {
            atn: port & 0x08 != 0,
            clock: port & 0x10 != 0,
            data: port & 0x20 != 0,
        }
    }

    /// The serial bus lines pulled low by the computer and the drives, except for one drive.
    fn serial_lines(&self, except: Option<usize>) -> SerialLines {
        let own = self.serial_outputs();
        let drives = self.drives.iter().enumerate();
        drives
            .filter(|&(n, _)| Some(n) != except)
            .fold(own, |lines, (_, drive)| lines.with(drive.outputs(own.atn)))
    }

    /// CIA 2 port A with the serial bus: CLK and DATA (bits 6 and 7) are high unless the
    /// computer or a drive pulls them low.
    fn serial_pins(&self) -> u8 {
        let lines = self.serial_lines(None);
        self.cia2.output_a() & 0x3F | (!lines.clock as u8) << 6 | (!lines.data as u8) << 7
    }

    /// The 16 KiB bank the VIC-II sees, from inverted CIA 2 outputs.
    fn vic_bank(&self) -> u8 {
        !self.cia2.output_a() & 0x03
    }

    /// Address of the text screen.
    pub(crate) fn screen_address(&self) -> u16 {
        (self.vic_bank() as u16) << 14 | self.vic.screen_base()
    }

    /// What the CPU currently sees at an address.
    pub fn area(&self, addr: u16) -> Area {
        let (exrom, game) = self
            .cartridge
            .as_ref()
            .map_or((true, true), Cartridge::lines);
        decode(addr, self.port.banking(), exrom, game)
    }

    fn read_io(&mut self, addr: u16) -> u8 {
        match addr >> 8 & 0x0F {
            0x0..=0x3 => self.vic.read(addr as u8),
            0x4..=0x7 => self.sid.read(addr as u8),
            0x8..=0xB => self.color_ram[(addr & 0x3FF) as usize] | self.vic.phi1_data() & 0xF0,
            0xC => {
                let (a, b) = self.port_lines();
                self.cia1.read(addr as u8, a, b)
            }
            0xD => {
                let (a, b) = (self.serial_pins(), self.cia2.output_b());
                self.cia2.read(addr as u8, a, b)
            }
            page => {
                let page = if page == 0xE {
                    IoPage::One
                } else {
                    IoPage::Two
                };
                let value = self
                    .cartridge
                    .as_mut()
                    .and_then(|cartridge| cartridge.read_io(page, addr as u8));
                value.unwrap_or(self.vic.phi1_data())
            }
        }
    }

    fn write_io(&mut self, addr: u16, value: u8) {
        match addr >> 8 & 0x0F {
            0x0..=0x3 => self.vic.write(addr as u8, value),
            0x4..=0x7 => {
                if addr == 0xD7FF {
                    self.debug_register = Some(value);
                }
                self.sid.write(addr as u8, value);
            }
            0x8..=0xB => self.color_ram[(addr & 0x3FF) as usize] = value & 0x0F,
            0xC => {
                self.cia1.write(addr as u8, value);
                self.update_light_pen();
            }
            0xD => self.cia2.write(addr as u8, value),
            page => {
                let page = if page == 0xE {
                    IoPage::One
                } else {
                    IoPage::Two
                };
                if let Some(cartridge) = &mut self.cartridge {
                    cartridge.write_io(page, addr as u8, value);
                }
            }
        }
    }
}

fn is_ultimax(cartridge: &Cartridge) -> bool {
    cartridge.lines() == (true, false)
}

impl Bus for Memory {
    fn read(&mut self, addr: u16) -> u8 {
        self.writes_in_a_row = 0;
        let offset = (addr & 0x1FFF) as usize;
        match self.area(addr) {
            Area::Ram => match addr {
                0 => self.port.ddr,
                1 => self.port.read_data(self.cycle, self.datasette.is_playing()),
                0x8000..=0x9FFF => {
                    let conflict = self
                        .cartridge
                        .as_ref()
                        .and_then(|cartridge| cartridge.low_conflict(offset));
                    self.ram[addr as usize] | conflict.unwrap_or(0)
                }
                _ => self.ram[addr as usize],
            },
            Area::Basic => self.roms.basic[offset],
            Area::Kernal => self.roms.kernal[offset],
            Area::Character => self.roms.character[offset & 0xFFF],
            Area::Io => self.read_io(addr),
            Area::RomL => self
                .cartridge
                .as_mut()
                .and_then(|cartridge| cartridge.read_low(offset))
                .unwrap_or(self.vic.phi1_data()),
            Area::RomH => self
                .cartridge
                .as_mut()
                .and_then(|cartridge| cartridge.read_high(offset))
                .unwrap_or(self.vic.phi1_data()),
            Area::Open => self.vic.phi1_data(),
        }
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.writes_in_a_row = self.writes_in_a_row.saturating_add(1);
        let area = self.area(addr);
        if area == Area::Io {
            return self.write_io(addr, value);
        }
        if let Some(cartridge) = &mut self.cartridge {
            if self.writes_in_a_row == 3 {
                cartridge.interrupt_started();
            }
            let ultimax = is_ultimax(cartridge);
            let offset = (addr & 0x1FFF) as usize;
            let mut kept = ultimax && area != Area::Ram;
            if addr >> 13 == 4 {
                cartridge.write_low(offset, value);
            } else if area == Area::RomH {
                kept |= cartridge.write_high(offset, value);
            }
            if kept {
                return;
            }
        }
        // Writes to ROM reach the RAM underneath.
        match addr {
            0 => self.port.write_ddr(value, self.cycle),
            1 => self.port.data = value,
            _ => {}
        }
        self.ram[addr as usize] = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::tests::crt;
    use crate::keyboard::Key;

    const REGIONS: [u16; 6] = [0x0000, 0x1000, 0x8000, 0xA000, 0xD000, 0xE000];

    /// The published PLA table: all 32 combinations of the five lines. Columns are the areas
    /// at $0000, $1000, $8000, $A000, $D000 and $E000. Letters: r RAM, b BASIC, k KERNAL,
    /// c character ROM, i I/O, l ROML, h ROMH, - open.
    #[test]
    fn decodes_all_banking_modes() {
        // Indexed by CHAREN:HIRAM:LORAM.
        let no_cartridge = [
            "rrrrrr", "rrrrcr", "rrrrck", "rrrbck", "rrrrrr", "rrrrir", "rrrrik", "rrrbik",
        ];
        let cartridge_8k = [
            "rrrrrr", "rrrrcr", "rrrrck", "rrlbck", "rrrrrr", "rrrrir", "rrrrik", "rrlbik",
        ];
        let cartridge_16k = [
            "rrrrrr", "rrrrrr", "rrrhck", "rrlhck", "rrrrrr", "rrrrir", "rrrhik", "rrlhik",
        ];
        let ultimax = ["r-l-ih"; 8];

        for (exrom, game, table) in [
            (true, true, no_cartridge),
            (false, true, cartridge_8k),
            (false, false, cartridge_16k),
            (true, false, ultimax),
        ] {
            for (port, expected) in table.iter().enumerate() {
                let areas: String = REGIONS
                    .iter()
                    .map(|&start| {
                        let area = decode(start, port as u8, exrom, game);
                        let last = if start == 0 { 0xFFF } else { start | 0xFFF };
                        assert_eq!(decode(last, port as u8, exrom, game), area);
                        match area {
                            Area::Ram => 'r',
                            Area::Basic => 'b',
                            Area::Kernal => 'k',
                            Area::Character => 'c',
                            Area::Io => 'i',
                            Area::RomL => 'l',
                            Area::RomH => 'h',
                            Area::Open => '-',
                        }
                    })
                    .collect();
                assert_eq!(&areas, expected, "port {port}, EXROM {exrom}, GAME {game}");
            }
        }
    }

    fn memory(cartridge: Option<Cartridge>) -> Memory {
        let roms = Roms {
            basic: Box::new([0xBA; 0x2000]),
            kernal: Box::new([0xEE; 0x2000]),
            character: Box::new([0xCC; 0x1000]),
        };
        Memory::new(roms, cartridge, Chips::C64)
    }

    #[test]
    fn port_switches_roms_and_writes_go_underneath() {
        let mut m = memory(None);
        // After reset the port pins are inputs, pulled high.
        assert_eq!((m.read(0xA000), m.read(0xE000)), (0xBA, 0xEE));
        m.write(0xA000, 1);
        m.write(0xE000, 2);
        assert_eq!((m.read(0xA000), m.read(0xE000)), (0xBA, 0xEE));
        m.write(1, 0x33);
        m.write(0, 0x2F);
        assert_eq!(m.read(0xD000), 0xCC);
        m.write(0xD000, 3);
        m.write(1, 0x30);
        assert_eq!((m.read(0xA000), m.read(0xD000), m.read(0xE000)), (1, 3, 2));
    }

    #[test]
    fn color_ram_is_four_bits_wide() {
        let mut m = memory(None);
        m.write(0xD800, 0xFF);
        m.write(0xDBFF, 0x05);
        assert_eq!((m.read(0xD800) & 0x0F, m.read(0xDBFF) & 0x0F), (0x0F, 0x05));
        assert_eq!(m.ram[0xD800], 0);
    }

    #[test]
    fn cartridges_appear() {
        let cartridge = |exrom, game, high| {
            let chips = [
                (0, 0x8000, vec![0x11; 0x2000]),
                (0, high, vec![0x22; 0x2000]),
            ];
            Cartridge::from_crt(&crt(0, exrom, game, &chips)).unwrap()
        };
        let mut m = memory(Some(cartridge(false, false, 0xA000)));
        assert_eq!(
            (m.read(0x8000), m.read(0xBFFF), m.read(0xE000)),
            (0x11, 0x22, 0xEE)
        );
        m.write(0x8000, 5);
        assert_eq!(m.ram[0x8000], 5);

        let mut m = memory(Some(cartridge(true, false, 0xE000)));
        assert_eq!((m.read(0x8000), m.read(0xFFFF)), (0x11, 0x22));
        m.write(0x5000, 5);
        assert_eq!(m.ram[0x5000], 0);
    }

    #[test]
    fn unconnected_port_pins_fade() {
        let mut m = memory(None);
        m.write(0, 0xFF);
        m.write(1, 0xFF);
        m.write(0, 0x00);
        assert_eq!(m.read(1), 0xDF);
        m.cycle += CpuPort::FADE_CYCLES;
        assert_eq!(m.read(1), 0x17);
    }

    #[test]
    fn keyboard_is_read_through_cia1() {
        let mut m = memory(None);
        m.keyboard.set_key(Key::A, true);
        m.write(0xDC02, 0xFF);
        m.write(0xDC00, 0xFD);
        assert_eq!(m.read(0xDC01), 0xFB);
        m.write(0xDC00, 0xFE);
        assert_eq!(m.read(0xDC01), 0xFF);
    }

    #[test]
    fn paddles_are_measured_every_512_cycles() {
        let mut m = memory(None);
        let run = |m: &mut Memory, cycles| {
            for _ in 0..cycles {
                m.tick_chips(0);
                m.cycle += 1;
            }
        };
        m.pots.set(2, [10, 20]);
        m.write(0xDC02, 0xC0);
        m.write(0xDC00, 0x80);
        run(&mut m, 1);
        assert_eq!((m.read(0xD419), m.read(0xD41A)), (10, 20));
        m.write(0xDC00, 0x40);
        run(&mut m, 511);
        assert_eq!(m.read(0xD419), 10);
        run(&mut m, 1);
        assert_eq!((m.read(0xD419), m.read(0xD41A)), (0xFF, 0xFF));
    }

    #[test]
    fn empty_serial_bus_echoes_our_outputs() {
        let mut m = memory(None);
        m.write(0xDD02, 0x3F);
        m.write(0xDD00, 0x07);
        assert_eq!(m.read(0xDD00), 0xC7);
        m.write(0xDD00, 0x17);
        assert_eq!(m.read(0xDD00), 0x97);
        m.write(0xDD00, 0x27);
        assert_eq!(m.read(0xDD00), 0x67);
    }
}
