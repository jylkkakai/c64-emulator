//! Saves the whole machine and brings it back. ROMs, cartridge contents, disks and tapes are
//! left out: the machine that loads a state needs the same ones, except that disks may have
//! changed.

use crate::machine::C64;

const MAGIC: &[u8] = b"C64 STATE\n";
/// Increase this whenever a type that is part of the machine's state changes.
const VERSION: u8 = 7;
const HEADER: usize = MAGIC.len() + 1 + 8;

/// A 64-bit FNV-1a hash. It finds mistakes, not forgeries.
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Hash(0xCBF2_9CE4_8422_2325)
    }

    fn add(&mut self, data: &[u8]) {
        for &byte in data {
            self.0 = (self.0 ^ byte as u64).wrapping_mul(0x100_0000_01B3);
        }
    }
}

impl C64 {
    /// Identifies the ROMs and the cartridge.
    fn rom_hash(&self) -> u64 {
        let memory = &self.memory;
        let mut hash = Hash::new();
        hash.add(&*memory.roms.basic);
        hash.add(&*memory.roms.kernal);
        hash.add(&*memory.roms.character);
        for drive in &memory.drives {
            hash.add(b"drive");
            hash.add(drive.rom());
        }
        if let Some(cartridge) = &memory.cartridge {
            hash.add(b"cartridge");
            cartridge.identify(|data| hash.add(data));
        }
        hash.0
    }

    /// The machine's state as a file. `note` is kept with it.
    pub fn save_state(&self, note: &str) -> Vec<u8> {
        let mut data = MAGIC.to_vec();
        data.push(VERSION);
        data.extend(self.rom_hash().to_le_bytes());
        data.extend(postcard::to_allocvec(&(note, self)).expect("the state can always be written"));
        let mut hash = Hash::new();
        hash.add(&data);
        data.extend(hash.0.to_le_bytes());
        data
    }

    /// Continues from a saved state. The disk and tape stay where they are. Returns the note. After an
    /// error the machine is unchanged.
    pub fn load_state(&mut self, data: &[u8]) -> Result<String, String> {
        if !data.starts_with(MAGIC) {
            return Err("not a saved state".into());
        }
        let (content, check) = data
            .split_last_chunk::<8>()
            .filter(|(content, _)| content.len() >= HEADER)
            .ok_or("the saved state is damaged")?;
        let mut hash = Hash::new();
        hash.add(content);
        if hash.0 != u64::from_le_bytes(*check) {
            return Err("the saved state is damaged".into());
        }
        if content[MAGIC.len()] != VERSION {
            return Err("saved by a different version of the emulator".into());
        }
        if content[MAGIC.len() + 1..HEADER] != self.rom_hash().to_le_bytes() {
            return Err(
                "saved with other ROMs, another cartridge or a different number of drives".into(),
            );
        }
        let (note, mut loaded): (String, C64) = postcard::from_bytes(&content[HEADER..])
            .map_err(|_| "the saved state is damaged".to_string())?;

        let (new, old) = (&mut loaded.memory, &mut self.memory);
        // The hash has made sure that both have the same drives, and a cartridge or none.
        std::mem::swap(&mut new.roms, &mut old.roms);
        new.sid.take_output(&mut old.sid);
        new.datasette.take_media(&mut old.datasette);
        for (new, old) in new.drives.iter_mut().zip(&mut old.drives) {
            new.take_media(old);
        }
        if let (Some(new), Some(old)) = (&mut new.cartridge, &mut old.cartridge) {
            new.take_rom(old);
        }
        *self = loaded;
        Ok(note)
    }
}

/// Lets serde handle byte arrays of any size, in a box or not.
pub(crate) mod bytes {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub(crate) trait Bytes: TryFrom<Vec<u8>> {
        fn slice(&self) -> &[u8];
    }

    impl<const N: usize> Bytes for [u8; N] {
        fn slice(&self) -> &[u8] {
            self
        }
    }

    impl<const N: usize> Bytes for Box<[u8; N]> {
        fn slice(&self) -> &[u8] {
            &**self
        }
    }

    pub(crate) fn serialize<S: Serializer>(data: &impl Bytes, to: S) -> Result<S::Ok, S::Error> {
        data.slice().serialize(to)
    }

    pub(crate) fn deserialize<'a, T: Bytes, D: Deserializer<'a>>(from: D) -> Result<T, D::Error> {
        let data = Vec::deserialize(from)?;
        let size = data.len();
        T::try_from(data).map_err(|_| serde::de::Error::invalid_length(size, &"another size"))
    }
}
