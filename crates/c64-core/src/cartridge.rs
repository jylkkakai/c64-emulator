//! Cartridges, read from `.crt` files. The types follow the descriptions in the VICE manual and
//! the notes on real hardware that come with VICE's test programs.

mod flash;

use flash::Flash;
use serde::{Deserialize, Serialize};

const BANK: usize = 0x2000;
/// Cycles until the Epyx FastLoad's capacitor is charged and turns the ROM off.
const EPYX_CYCLES: u16 = 512;

type Bank = Box<[u8; BANK]>;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
enum Kind {
    /// ROM without bank switching.
    Generic,
    ActionReplay,
    /// Also the Atomic Power, an Action Replay with one more memory layout.
    NordicPower,
    FinalCartridge3,
    SimonsBasic,
    Ocean,
    FunPlay,
    SuperGames,
    EpyxFastload,
    System3,
    Dinamic,
    Zaxxon,
    MagicDesk,
    MagicDesk16,
    EasyFlash,
}

impl Kind {
    fn from_number(number: u16) -> Result<Kind, String> {
        Ok(match number {
            0 => Kind::Generic,
            1 => Kind::ActionReplay,
            3 => Kind::FinalCartridge3,
            4 => Kind::SimonsBasic,
            5 => Kind::Ocean,
            7 => Kind::FunPlay,
            8 => Kind::SuperGames,
            9 => Kind::NordicPower,
            10 => Kind::EpyxFastload,
            15 => Kind::System3,
            17 => Kind::Dinamic,
            18 => Kind::Zaxxon,
            19 => Kind::MagicDesk,
            32 => Kind::EasyFlash,
            85 => Kind::MagicDesk16,
            _ => return Err(format!("cartridge type {number} is not supported")),
        })
    }

    fn number(self) -> u16 {
        (0..=u8::MAX as u16)
            .find(|&number| Kind::from_number(number) == Ok(self))
            .expect("every kind has a number")
    }
}

/// The two pages of I/O space that cartridges can use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum IoPage {
    /// $DE00
    One,
    /// $DF00
    Two,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Cartridge {
    kind: Kind,
    name: String,
    /// ROM for $8000 (ROML), and for $A000 or $E000 (ROMH).
    #[serde(skip)]
    low: Vec<Bank>,
    #[serde(skip)]
    high: Vec<Bank>,
    ram: Vec<u8>,
    /// The EasyFlash's two chips, instead of `low` and `high`.
    #[serde(skip)]
    flash: Option<[Flash; 2]>,

    /// The lines after a reset.
    start_lines: (bool, bool),
    /// The EXROM and GAME lines. They are active low, so false means asserted.
    exrom: bool,
    game: bool,
    bank: usize,
    /// The cartridge's registers still answer.
    enabled: bool,
    ram_enabled: bool,
    /// Nordic Power's extra layout: ROM at $8000 and RAM at $A000.
    ram_is_high: bool,
    /// Pulls the NMI line low.
    nmi: bool,
    /// The freeze button was pressed, and the CPU hasn't answered the interrupt yet.
    freezing: bool,
    /// The freezer has taken over and forces Ultimax mode.
    frozen: bool,
    capacitor: u16,
}

impl Cartridge {
    pub fn from_crt(data: &[u8]) -> Result<Self, String> {
        if data.len() < 0x40 || !data.starts_with(b"C64 CARTRIDGE") {
            return Err("not a C64 cartridge file".into());
        }
        let kind = Kind::from_number(u16::from_be_bytes([data[0x16], data[0x17]]))?;
        let name = data[0x20..0x40]
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as char)
            .collect::<String>();
        let mut cartridge = Cartridge {
            kind,
            name: name.trim().to_string(),
            low: Vec::new(),
            high: Vec::new(),
            ram: Vec::new(),
            flash: None,
            start_lines: (data[0x18] != 0, data[0x19] != 0),
            exrom: false,
            game: false,
            bank: 0,
            enabled: false,
            ram_enabled: false,
            ram_is_high: false,
            nmi: false,
            freezing: false,
            frozen: false,
            capacitor: 0,
        };
        let header = u32::from_be_bytes(data[0x10..0x14].try_into().unwrap()) as usize;
        let mut rest = data.get(header.max(0x40)..).unwrap_or_default();
        while rest.len() >= 0x10 {
            if !rest.starts_with(b"CHIP") {
                return Err("damaged cartridge file: a chip is missing".into());
            }
            let word = |at: usize| u16::from_be_bytes([rest[at], rest[at + 1]]) as usize;
            let (bank, address, size) = (word(10), word(12), word(14));
            let content = rest
                .get(0x10..0x10 + size)
                .ok_or("damaged cartridge file: a chip is incomplete")?;
            cartridge.add_chip(bank, address, content)?;
            let length = u32::from_be_bytes(rest[4..8].try_into().unwrap()) as usize;
            rest = rest.get(length.max(0x10 + size)..).unwrap_or_default();
        }
        if cartridge.low.is_empty() && cartridge.high.is_empty() {
            return Err("the cartridge file has no ROM".into());
        }
        cartridge.finish();
        cartridge.reset();
        Ok(cartridge)
    }

    fn add_chip(&mut self, bank: usize, address: usize, content: &[u8]) -> Result<(), String> {
        if !matches!(content.len(), 0x800 | 0x1000 | 0x2000 | 0x4000) || bank >= 256 {
            return Err(format!(
                "unexpected chip: {} bytes in bank {bank}",
                content.len()
            ));
        }
        let bank = match self.kind {
            // These banks are numbered by the value that selects them.
            Kind::FunPlay => fun_play_bank(bank as u8),
            _ => bank,
        };
        for (i, part) in content.chunks(BANK).enumerate() {
            let place = match address + i * BANK {
                0x8000..=0x9FFF => &mut self.low,
                // The larger Ocean cartridges simply have all their banks in one row.
                0xA000..=0xBFFF if self.kind == Kind::Ocean => &mut self.low,
                0xA000..=0xBFFF | 0xE000..=0xFFFF => &mut self.high,
                other => return Err(format!("unexpected chip at {other:04X}")),
            };
            if place.len() <= bank {
                place.resize(bank + 1, Box::new([0xFF; BANK]));
            }
            // Smaller chips repeat.
            for piece in place[bank].chunks_mut(part.len()) {
                piece.copy_from_slice(part);
            }
        }
        Ok(())
    }

    /// Fits the parts the file doesn't mention.
    fn finish(&mut self) {
        self.ram = match self.kind {
            Kind::ActionReplay | Kind::NordicPower => vec![0; BANK],
            Kind::EasyFlash => vec![0; 0x100],
            _ => Vec::new(),
        };
        if self.kind == Kind::EasyFlash {
            let chip = |banks: &mut Vec<Bank>| Flash::new(&std::mem::take(banks));
            self.flash = Some([chip(&mut self.low), chip(&mut self.high)]);
        }
        // The lines in the file are often wrong, but for these types they are known.
        match self.kind {
            Kind::Generic => {}
            Kind::Ocean if self.low.len() > 32 => self.start_lines = (false, true),
            Kind::Ocean
            | Kind::FinalCartridge3
            | Kind::SuperGames
            | Kind::Zaxxon
            | Kind::MagicDesk16 => self.start_lines = (false, false),
            Kind::EasyFlash => self.start_lines = (true, false),
            _ => self.start_lines = (false, true),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Takes the ROM or flash memory, which a saved state leaves out, from the same cartridge.
    pub(crate) fn take_rom(&mut self, old: &mut Cartridge) {
        self.low = std::mem::take(&mut old.low);
        self.high = std::mem::take(&mut old.high);
        self.flash = old.flash.take();
    }

    /// Feeds what tells this cartridge from others to `add`. Flash memory can change, so it
    /// doesn't count.
    pub(crate) fn identify(&self, mut add: impl FnMut(&[u8])) {
        add(&self.kind.number().to_le_bytes());
        add(self.name.as_bytes());
        for bank in self.low.iter().chain(&self.high) {
            add(&**bank);
        }
    }

    pub(crate) fn reset(&mut self) {
        (self.exrom, self.game) = self.start_lines;
        self.bank = 0;
        self.enabled = true;
        self.ram_enabled = false;
        self.ram_is_high = false;
        self.nmi = false;
        self.freezing = false;
        self.frozen = false;
        self.capacitor = EPYX_CYCLES;
        if let Some(chips) = &mut self.flash {
            chips.iter_mut().for_each(Flash::reset);
        }
    }

    /// Whether there is a button that stops the running program.
    pub fn has_freezer(&self) -> bool {
        matches!(
            self.kind,
            Kind::ActionReplay | Kind::NordicPower | Kind::FinalCartridge3
        )
    }

    /// Presses the freeze button, if there is one.
    pub fn freeze(&mut self) {
        if self.has_freezer() && !self.frozen {
            self.freezing = true;
            self.nmi = true;
        }
    }

    /// The CPU answers an interrupt. The freezer takes over in time to supply the vector.
    pub(crate) fn interrupt_started(&mut self) {
        if !std::mem::take(&mut self.freezing) {
            return;
        }
        self.frozen = true;
        self.enabled = true;
        self.ram_enabled = false;
        self.ram_is_high = false;
        // The Final Cartridge has its freezer in the last bank.
        self.bank = match self.kind {
            Kind::FinalCartridge3 => 3,
            _ => 0,
        };
        (self.exrom, self.game) = (true, false);
    }

    /// Levels of the EXROM and GAME lines.
    pub(crate) fn lines(&self) -> (bool, bool) {
        (self.exrom, self.game)
    }

    pub(crate) fn nmi(&self) -> bool {
        self.nmi
    }

    /// Runs one clock cycle.
    pub(crate) fn tick(&mut self) {
        if self.kind == Kind::EpyxFastload && self.capacitor > 0 {
            self.capacitor -= 1;
            self.exrom = self.capacitor == 0;
        }
    }

    fn discharge(&mut self) {
        if self.kind == Kind::EpyxFastload {
            self.capacitor = EPYX_CYCLES;
            self.exrom = false;
        }
    }

    fn has_low_ram(&self) -> bool {
        self.ram_enabled && !self.ram_is_high
    }

    fn rom(banks: &[Bank], bank: usize) -> Option<&[u8; BANK]> {
        // Address lines that don't exist are ignored.
        banks
            .get(bank % banks.len().max(1).next_power_of_two())
            .map(|bank| &**bank)
    }

    /// The ROM at $E000 in Ultimax mode, where the VIC-II sees it too.
    pub(crate) fn high_rom(&self) -> Option<&[u8; BANK]> {
        if let Some([_, chip]) = &self.flash {
            return Some(chip.bank(self.bank));
        }
        match self.kind {
            // One ROM for both places.
            Kind::Ocean | Kind::ActionReplay | Kind::NordicPower => Self::rom(&self.low, self.bank),
            _ => Self::rom(&self.high, self.bank),
        }
    }

    /// Reads from $8000-$9FFF (ROML).
    pub(crate) fn read_low(&mut self, offset: usize) -> Option<u8> {
        self.discharge();
        if self.kind == Kind::Zaxxon {
            // The half that is read selects the bank at $A000.
            self.bank = offset >> 12;
            return Self::rom(&self.low, 0).map(|rom| rom[offset]);
        }
        if self.has_low_ram() {
            return Some(self.ram[offset]);
        }
        if let Some([chip, _]) = &self.flash {
            return Some(chip.read(self.bank, offset));
        }
        Self::rom(&self.low, self.bank).map(|rom| rom[offset])
    }

    /// Reads from $A000 or $E000 (ROMH).
    pub(crate) fn read_high(&mut self, offset: usize) -> Option<u8> {
        if self.ram_is_high {
            return Some(self.ram[offset]);
        }
        if let Some([_, chip]) = &self.flash {
            return Some(chip.read(self.bank, offset));
        }
        self.high_rom().map(|rom| rom[offset])
    }

    /// What an Action Replay puts on the bus at $8000 while the computer's RAM answers too. That
    /// can damage real ones.
    pub(crate) fn low_conflict(&self, offset: usize) -> Option<u8> {
        let conflict =
            self.kind == Kind::ActionReplay && self.ram_enabled && self.exrom && self.game;
        conflict.then(|| self.ram[offset])
    }

    /// Writes to $8000-$9FFF, which mostly go to the computer's RAM as well.
    pub(crate) fn write_low(&mut self, offset: usize, value: u8) {
        if self.has_low_ram() {
            self.ram[offset] = value;
        } else if let ((true, false), Some([chip, _])) = (self.lines(), &mut self.flash) {
            // Only Ultimax mode passes on writes.
            chip.write(self.bank, offset, value);
        }
    }

    /// Writes to $A000 or $E000 (ROMH). Returns whether the cartridge keeps them to itself.
    pub(crate) fn write_high(&mut self, offset: usize, value: u8) -> bool {
        if self.ram_is_high {
            self.ram[offset] = value;
            return true;
        }
        if let ((true, false), Some([_, chip])) = (self.lines(), &mut self.flash) {
            chip.write(self.bank, offset, value);
        }
        false
    }

    pub(crate) fn read_io(&mut self, page: IoPage, offset: u8) -> Option<u8> {
        let low = offset as usize;
        match (self.kind, page) {
            (Kind::EpyxFastload, IoPage::One) => {
                self.discharge();
                None
            }
            (Kind::System3 | Kind::Dinamic, IoPage::One) => {
                self.bank = low;
                None
            }
            (Kind::EpyxFastload, IoPage::Two) => {
                Self::rom(&self.low, 0).map(|rom| rom[0x1F00 | low])
            }
            (Kind::EasyFlash, IoPage::Two) => Some(self.ram[low]),
            (Kind::ActionReplay | Kind::NordicPower, IoPage::Two) if self.enabled => {
                if self.ram_enabled {
                    return Some(self.ram[0x1F00 | low]);
                }
                Self::rom(&self.low, self.bank).map(|rom| rom[0x1F00 | low])
            }
            (Kind::FinalCartridge3, _) => {
                let start = if page == IoPage::One { 0x1E00 } else { 0x1F00 };
                Self::rom(&self.low, self.bank).map(|rom| rom[start | low])
            }
            _ => None,
        }
    }

    pub(crate) fn write_io(&mut self, page: IoPage, offset: u8, value: u8) {
        let value_bank = value as usize;
        match (self.kind, page) {
            (Kind::ActionReplay | Kind::NordicPower, IoPage::One) if self.enabled => {
                self.write_freezer(value);
            }
            (Kind::ActionReplay | Kind::NordicPower, IoPage::Two)
                if self.enabled && self.ram_enabled =>
            {
                self.ram[0x1F00 | offset as usize] = value;
            }
            (Kind::FinalCartridge3, IoPage::Two) if offset == 0xFF && self.enabled => {
                self.bank = value_bank & 3;
                self.exrom = value & 0x10 != 0;
                self.game = value & 0x20 != 0;
                self.nmi = value & 0x40 == 0;
                self.enabled = value & 0x80 == 0;
                self.frozen = false;
            }
            (Kind::SimonsBasic, IoPage::One) => self.game = value == 0,
            (Kind::Ocean, IoPage::One) => self.bank = value_bank & 0x3F,
            (Kind::FunPlay, IoPage::One) => {
                self.bank = fun_play_bank(value);
                self.exrom = value & 0xC6 == 0x86;
            }
            (Kind::SuperGames, IoPage::Two) if self.enabled => {
                self.bank = value_bank & 3;
                (self.exrom, self.game) = (value & 4 != 0, value & 4 != 0);
                self.enabled = value & 8 == 0;
            }
            (Kind::EpyxFastload, IoPage::One) => self.discharge(),
            (Kind::System3, IoPage::One) => self.bank = offset as usize,
            (Kind::MagicDesk | Kind::MagicDesk16, IoPage::One) => {
                self.bank = value_bank & 0x7F;
                self.exrom = value & 0x80 != 0;
                self.game = self.kind == Kind::MagicDesk || self.exrom;
            }
            (Kind::EasyFlash, IoPage::One) if offset & 2 == 0 => self.bank = value_bank & 0x3F,
            (Kind::EasyFlash, IoPage::One) => {
                self.exrom = value & 2 == 0;
                // Unless bit 2 is set, a switch on the cartridge decides, which is set to start.
                self.game = value & 4 != 0 && value & 1 == 0;
            }
            (Kind::EasyFlash, IoPage::Two) => self.ram[offset as usize] = value,
            _ => {}
        }
    }

    /// The register of the Action Replay and its relatives.
    fn write_freezer(&mut self, value: u8) {
        self.bank = value as usize >> 3 & 3;
        self.ram_enabled = value & 0x20 != 0;
        self.enabled = value & 0x04 == 0;
        if value & 0x40 != 0 {
            self.frozen = false;
            self.nmi = false;
        }
        self.ram_is_high = self.kind == Kind::NordicPower && !self.frozen && value & 0x67 == 0x22;
        (self.exrom, self.game) = if self.frozen {
            (true, false)
        } else if !self.enabled {
            (true, true)
        } else if self.ram_is_high {
            (false, false)
        } else {
            (value & 2 != 0, value & 1 == 0)
        };
    }

    /// Whether the program changed the flash memory.
    pub fn changed(&self) -> bool {
        self.flash
            .as_ref()
            .is_some_and(|chips| chips.iter().any(|chip| chip.changed))
    }

    pub fn mark_saved(&mut self) {
        if let Some(chips) = &mut self.flash {
            chips.iter_mut().for_each(|chip| chip.changed = false);
        }
    }

    /// A `.crt` file with the current contents of an EasyFlash.
    pub fn to_crt(&self) -> Result<Vec<u8>, String> {
        let chips = self
            .flash
            .as_ref()
            .ok_or("only EasyFlash cartridges can change")?;
        let mut data = b"C64 CARTRIDGE   ".to_vec();
        data.extend(0x40u32.to_be_bytes());
        data.extend([1, 0]);
        data.extend(self.kind.number().to_be_bytes());
        data.extend([self.start_lines.0 as u8, self.start_lines.1 as u8]);
        data.resize(0x20, 0);
        data.extend(self.name.chars().map(|c| c as u8).take(0x20));
        data.resize(0x40, 0);
        for bank in 0..flash::BANKS {
            for (chip, address) in chips.iter().zip([0x8000u16, 0xA000]) {
                let content = chip.bank(bank);
                // Empty banks can be left out, but a file needs at least one.
                if bank > 0 && content.iter().all(|&byte| byte == 0xFF) {
                    continue;
                }
                data.extend(b"CHIP");
                data.extend((BANK as u32 + 0x10).to_be_bytes());
                for field in [2, bank as u16, address, BANK as u16] {
                    data.extend(field.to_be_bytes());
                }
                data.extend(content);
            }
        }
        Ok(data)
    }
}

/// Fun Play scatters the bank number over the register: bits 5-3, then bit 0 on top.
fn fun_play_bank(value: u8) -> usize {
    (value >> 3 & 7 | (value & 1) << 3) as usize
}

#[cfg(test)]
pub(crate) mod tests;
