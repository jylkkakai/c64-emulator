//! Disk images, held the way the drive's head sees them: as a string of bits per track.

/// The head can stop at half tracks, from track 1 to 42.5.
pub(super) const HALF_TRACKS: usize = 84;
const SECTOR_SIZE: usize = 256;

/// Codes for four data bits each. No more than two zeros follow each other, and never more than
/// eight ones, so that ten ones can mark the start of a block.
const GCR: [u8; 16] = [
    0x0A, 0x0B, 0x12, 0x13, 0x0E, 0x0F, 0x16, 0x17, 0x09, 0x19, 0x1A, 0x1B, 0x0D, 0x1D, 0x1E, 0x15,
];

/// Ones that make a sync mark.
pub(super) const SYNC_BITS: u32 = 10;

const HEADER_MARK: u8 = 0x08;
const DATA_MARK: u8 = 0x07;

fn sectors_on(track: usize) -> usize {
    match track {
        ..=17 => 21,
        18..=24 => 19,
        25..=30 => 18,
        _ => 17,
    }
}

/// Bytes that fit on a track at the drive's standard speed for it.
fn track_length(track: usize) -> usize {
    match track {
        ..=17 => 7692,
        18..=24 => 7142,
        25..=30 => 6666,
        _ => 6250,
    }
}

#[derive(Clone, Debug)]
pub struct Disk {
    /// By half track. Empty if nothing was ever written there.
    tracks: Vec<Vec<u8>>,
    /// Number of tracks in the .d64 file it came from, or 0 for other formats.
    d64_tracks: usize,
    /// The .d64 file marked unreadable sectors, which `to_d64` can't reproduce.
    has_errors: bool,
    pub write_protected: bool,
    changed: bool,
}

impl Disk {
    /// Reads a .d64 or .g64 image.
    pub fn from_image(data: &[u8]) -> Result<Self, String> {
        if data.starts_with(b"GCR-1541") {
            Self::from_g64(data)
        } else {
            Self::from_d64(data)
        }
    }

    /// A .d64 file has only the contents of the sectors, optionally followed by a status byte
    /// for each. The rest of the track is made up here.
    fn from_d64(data: &[u8]) -> Result<Self, String> {
        let blocks = |tracks: usize| (1..=tracks).map(sectors_on).sum::<usize>();
        let (tracks, with_errors) = [35, 40, 42]
            .into_iter()
            .flat_map(|tracks| [(tracks, false), (tracks, true)])
            .find(|&(tracks, errors)| {
                data.len() == blocks(tracks) * (SECTOR_SIZE + errors as usize)
            })
            .ok_or(format!("not a .d64 or .g64 image ({} bytes)", data.len()))?;
        let (contents, errors) = data.split_at(blocks(tracks) * SECTOR_SIZE);
        // The disk's two-byte ID is in the block allocation map, on track 18.
        let id = blocks(17) * SECTOR_SIZE + 0xA2;
        let id = [data[id], data[id + 1]];

        let mut disk = Disk {
            tracks: vec![Vec::new(); HALF_TRACKS],
            d64_tracks: tracks,
            has_errors: errors.iter().any(|&error| error > 1),
            write_protected: false,
            changed: false,
        };
        let mut sectors = contents.chunks(SECTOR_SIZE).enumerate();
        for track in 1..=tracks {
            let count = sectors_on(track);
            let length = track_length(track);
            let mut bytes = Vec::with_capacity(length);
            for sector in 0..count {
                let (index, content) = sectors.next().unwrap();
                let error = if with_errors { errors[index] } else { 1 };
                write_sector(&mut bytes, track as u8, sector as u8, id, content, error);
                // Spread what is left of the track over the gaps.
                bytes.resize(length * (sector + 1) / count, 0x55);
            }
            disk.tracks[(track - 1) * 2] = bytes;
        }
        Ok(disk)
    }

    /// A .g64 file has the bits of each track.
    fn from_g64(data: &[u8]) -> Result<Self, String> {
        let damaged = || "damaged .g64 image".to_string();
        let count = (*data.get(9).ok_or_else(damaged)? as usize).min(HALF_TRACKS);
        let mut tracks = vec![Vec::new(); HALF_TRACKS];
        for (n, track) in tracks.iter_mut().enumerate().take(count) {
            let entry = 12 + n * 4;
            let offset = data.get(entry..entry + 4).ok_or_else(damaged)?;
            let offset = u32::from_le_bytes(offset.try_into().unwrap()) as usize;
            if offset == 0 {
                continue;
            }
            let length = data.get(offset..offset + 2).ok_or_else(damaged)?;
            let start = offset + 2;
            let end = start + u16::from_le_bytes(length.try_into().unwrap()) as usize;
            *track = data.get(start..end).ok_or_else(damaged)?.to_vec();
        }
        Ok(Disk {
            tracks,
            d64_tracks: 0,
            has_errors: false,
            write_protected: false,
            changed: false,
        })
    }

    /// Whether `to_d64` can keep everything on the disk.
    pub fn can_be_saved(&self) -> bool {
        self.d64_tracks != 0 && !self.has_errors
    }

    /// The contents as a .d64 file. Fails for other formats, and if a sector can't be read.
    pub fn to_d64(&self) -> Result<Vec<u8>, String> {
        if !self.can_be_saved() {
            return Err("only disks from .d64 files without errors can be saved".into());
        }
        let mut data = Vec::new();
        for track in 1..=self.d64_tracks {
            let sectors = read_sectors(&self.tracks[(track - 1) * 2], track as u8);
            for sector in 0..sectors_on(track) {
                let content = sectors
                    .iter()
                    .find(|(n, _)| *n as usize == sector)
                    .ok_or(format!("can't read track {track}, sector {sector}"))?;
                data.extend(&content.1);
            }
        }
        Ok(data)
    }

    /// Whether the drive wrote to the disk since it was loaded or last marked as saved.
    pub fn changed(&self) -> bool {
        self.changed
    }

    pub fn mark_saved(&mut self) {
        self.changed = false;
    }

    /// Bits on a track.
    pub(super) fn length(&self, half_track: usize) -> usize {
        match self.tracks[half_track].len() {
            0 => track_length(half_track / 2 + 1) * 8,
            length => length * 8,
        }
    }

    pub(super) fn bit(&self, half_track: usize, position: usize) -> bool {
        self.tracks[half_track]
            .get(position / 8)
            .is_some_and(|byte| byte & 0x80 >> (position % 8) != 0)
    }

    pub(super) fn set_bit(&mut self, half_track: usize, position: usize, value: bool) {
        self.changed = true;
        let length = self.length(half_track) / 8;
        let track = &mut self.tracks[half_track];
        track.resize(length, 0);
        let mask = 0x80 >> (position % 8);
        if value {
            track[position / 8] |= mask;
        } else {
            track[position / 8] &= !mask;
        }
    }
}

fn encode(bytes: &mut Vec<u8>, data: &[u8]) {
    for group in data.chunks(4) {
        let bits = group.iter().fold(0u64, |bits, &byte| {
            bits << 10 | (GCR[byte as usize >> 4] as u64) << 5 | GCR[byte as usize & 0x0F] as u64
        });
        bytes.extend(&bits.to_be_bytes()[3..]);
    }
}

/// `error` is the status byte of a .d64 file: the drive's error number minus 18, with 1 for "no
/// error".
fn write_sector(
    bytes: &mut Vec<u8>,
    track: u8,
    sector: u8,
    id: [u8; 2],
    content: &[u8],
    error: u8,
) {
    let sync = if error == 3 { 0x55 } else { 0xFF };
    let id = if error == 11 { id.map(|n| !n) } else { id };
    let damage = |code| if error == code { 0xFF } else { 0 };
    let header_sum = track ^ sector ^ id[0] ^ id[1] ^ damage(9);
    bytes.extend([sync; 5]);
    let mark = HEADER_MARK ^ damage(2);
    encode(
        bytes,
        &[mark, header_sum, sector, track, id[1], id[0], 0x0F, 0x0F],
    );
    bytes.extend([0x55; 9]);
    bytes.extend([sync; 5]);
    // A wrong mark must start with a zero bit, or it would become part of the sync mark.
    let mut block = vec![if error == 4 { 0 } else { DATA_MARK }];
    block.extend(content);
    let sum = content.iter().fold(0, |sum, byte| sum ^ byte);
    block.extend([sum ^ damage(5), 0, 0]);
    encode(bytes, &block);
}

/// Finds the readable sectors of a track, as the drive would.
fn read_sectors(track: &[u8], number: u8) -> Vec<(u8, Vec<u8>)> {
    let length = track.len() * 8;
    let bit = |i: usize| track[i / 8 % track.len()] >> (7 - i % 8) & 1;
    // Decodes bytes from a bit position.
    let decode = |start: usize, count: usize| -> Option<Vec<u8>> {
        let nibble = |at: usize| {
            let code = (at..at + 5).fold(0, |code, i| code << 1 | bit(i));
            GCR.iter().position(|&c| c == code).map(|n| n as u8)
        };
        (0..count)
            .map(|n| Some(nibble(start + n * 10)? << 4 | nibble(start + n * 10 + 5)?))
            .collect()
    };
    let mut sectors: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut header = None;
    let mut ones = 0;
    // Go a little past one turn, for a block that crosses the start of the track.
    for i in 0..if length == 0 { 0 } else { length + 6000 } {
        if bit(i) == 1 {
            ones += 1;
            continue;
        }
        if ones >= SYNC_BITS {
            match decode(i, 1).as_deref() {
                Some([HEADER_MARK]) => {
                    header = decode(i, 6)
                        .filter(|h| h[1..].iter().fold(0, |sum, b| sum ^ b) == 0)
                        .filter(|h| h[3] == number)
                        .map(|h| h[2]);
                }
                Some([DATA_MARK]) => {
                    if let (Some(sector), Some(block)) = (header.take(), decode(i, 258)) {
                        let sum = block[1..].iter().fold(0, |sum, b| sum ^ b);
                        if sum == 0 && !sectors.iter().any(|(n, _)| *n == sector) {
                            sectors.push((sector, block[1..257].to_vec()));
                        }
                    }
                }
                _ => {}
            }
        }
        ones = 0;
    }
    sectors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(tracks: usize) -> Vec<u8> {
        let blocks: usize = (1..=tracks).map(sectors_on).sum();
        (0..blocks * SECTOR_SIZE)
            .map(|i| (i * 7 + i / 256) as u8)
            .collect()
    }

    #[test]
    fn d64_survives_encoding() {
        for tracks in [35, 40, 42] {
            let image = image(tracks);
            let disk = Disk::from_image(&image).unwrap();
            assert!(disk.to_d64().unwrap() == image, "{tracks} tracks");
        }
    }

    #[test]
    fn d64_tracks_have_the_right_length() {
        let disk = Disk::from_image(&image(35)).unwrap();
        for (track, length) in [(1, 7692), (18, 7142), (25, 6666), (35, 6250)] {
            assert_eq!(disk.length((track - 1) * 2), length * 8);
        }
    }

    #[test]
    fn other_files_are_refused() {
        assert!(Disk::from_image(&[0; 1000]).is_err());
        assert!(Disk::from_image(b"GCR-1541").is_err());
    }
}
