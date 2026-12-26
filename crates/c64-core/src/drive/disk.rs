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

/// The drive's clock setting for a track: 3 is the fastest.
fn speed_zone(track: usize) -> u32 {
    match track {
        ..=17 => 3,
        18..=24 => 2,
        25..=30 => 1,
        _ => 0,
    }
}

/// Makes room for all tracks in the tables of a .g64 file, which are followed by the tracks.
fn extend_g64_tables(file: &mut Vec<u8>) {
    let count = file[9] as usize;
    let missing = HALF_TRACKS - count;
    let tables = 12..12 + count * 8;
    let (places, speeds) = file[tables.clone()].split_at(count * 4);
    // Small numbers in the second table are speeds, and not places in the file.
    let moved = |table: &[u8], smallest: u32| -> Vec<u8> {
        let mut table: Vec<u8> = table
            .chunks(4)
            .map(|entry| u32::from_le_bytes(entry.try_into().unwrap()))
            .map(|place| match place {
                _ if place < smallest => place,
                _ => place + missing as u32 * 8,
            })
            .flat_map(u32::to_le_bytes)
            .collect();
        table.resize(HALF_TRACKS * 4, 0);
        table
    };
    let new = [moved(places, 1), moved(speeds, 4)].concat();
    file.splice(tables, new);
    file[9] = HALF_TRACKS as u8;
}

#[derive(Clone, Debug)]
pub struct Disk {
    /// By half track. Empty if nothing was ever written there.
    tracks: Vec<Vec<u8>>,
    format: Format,
    pub write_protected: bool,
    /// Half tracks the drive wrote to since the disk was loaded or last marked as saved.
    changed: [bool; HALF_TRACKS],
}

/// The kind of file the disk came from.
#[derive(Clone, Debug)]
enum Format {
    D64 {
        tracks: usize,
        /// The file marked unreadable sectors, which `to_image` can't reproduce.
        has_errors: bool,
    },
    /// Has the file itself, because it can contain more than we use.
    G64(Vec<u8>),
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
            format: Format::D64 {
                tracks,
                has_errors: errors.iter().any(|&error| error > 1),
            },
            write_protected: false,
            changed: [false; HALF_TRACKS],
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
        if data.len() < 12 + data[9] as usize * 8 {
            return Err(damaged());
        }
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
            format: Format::G64(data.to_vec()),
            write_protected: false,
            changed: [false; HALF_TRACKS],
        })
    }

    /// Whether `to_image` can keep everything on the disk.
    pub fn can_be_saved(&self) -> bool {
        !matches!(
            self.format,
            Format::D64 {
                has_errors: true,
                ..
            }
        )
    }

    /// The disk as a file of the kind it came from.
    pub fn to_image(&self) -> Result<Vec<u8>, String> {
        match &self.format {
            Format::D64 {
                has_errors: true, ..
            } => Err("a .d64 file with error information can't be changed".into()),
            Format::D64 { tracks, .. } => self.to_d64(*tracks),
            Format::G64(file) => Ok(self.to_g64(file)),
        }
    }

    /// Replaces the changed tracks in a .g64 file.
    fn to_g64(&self, file: &[u8]) -> Vec<u8> {
        let mut file = file.to_vec();
        let changed = |n: &usize| self.changed[*n];
        if (file[9] as usize..HALF_TRACKS).any(|n| changed(&n)) {
            extend_g64_tables(&mut file);
        }
        let count = file[9] as usize;
        let table = 12..12 + count * 4;
        for n in (0..HALF_TRACKS).filter(changed) {
            let track = &self.tracks[n];
            let length = (track.len() as u16).to_le_bytes();
            let entry = 12 + n * 4;
            let place: [u8; 4] = file[entry..entry + 4].try_into().unwrap();
            let offset = u32::from_le_bytes(place) as usize;
            // Some files use the same data for several tracks.
            let shared = file[table.clone()]
                .chunks(4)
                .filter(|&e| e == place)
                .count()
                > 1;
            if offset != 0 && !shared && file[offset..offset + 2] == length {
                file[offset + 2..][..track.len()].copy_from_slice(track);
                continue;
            }
            if offset == 0 {
                let speed = table.end + n * 4;
                file[speed..speed + 4].copy_from_slice(&speed_zone(n / 2 + 1).to_le_bytes());
            }
            let end = file.len() as u32;
            file[entry..entry + 4].copy_from_slice(&end.to_le_bytes());
            let longest = u16::from_le_bytes([file[10], file[11]]).max(track.len() as u16);
            file[10..12].copy_from_slice(&longest.to_le_bytes());
            file.extend(length);
            file.extend(track);
            file.resize(end as usize + 2 + longest as usize, 0);
        }
        file
    }

    /// Fails if a sector can't be read.
    fn to_d64(&self, tracks: usize) -> Result<Vec<u8>, String> {
        let mut data = Vec::new();
        for track in 1..=tracks {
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
        self.changed.contains(&true)
    }

    /// `image` is what `to_image` returned.
    pub fn mark_saved(&mut self, image: Vec<u8>) {
        self.changed = [false; HALF_TRACKS];
        if let Format::G64(file) = &mut self.format {
            *file = image;
        }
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
        self.changed[half_track] = true;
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

/// A .d64 file of an empty disk, as the drive would format it. The name has at most 16
/// characters. Disks need different IDs, because the drive notices by them that a disk was changed.
pub fn blank_d64(name: &str, id: [u8; 2]) -> Vec<u8> {
    let blocks = |tracks: usize| (1..=tracks).map(sectors_on).sum::<usize>();
    let mut data = vec![0; blocks(35) * SECTOR_SIZE];
    let map = &mut data[blocks(17) * SECTOR_SIZE..][..2 * SECTOR_SIZE];
    // The directory starts at track 18, sector 1. "A" is the disk format.
    map[..3].copy_from_slice(&[18, 1, b'A']);
    for track in 1..=35 {
        let count = sectors_on(track);
        // A set bit is a free sector. The map and the directory use two.
        let (free, bits) = match track {
            18 => (count - 2, (1u32 << count) - 4),
            _ => (count, (1 << count) - 1),
        };
        map[track * 4] = free as u8;
        map[track * 4 + 1..][..3].copy_from_slice(&bits.to_le_bytes()[..3]);
    }
    map[0x90..0xAB].fill(0xA0);
    for (place, letter) in map[0x90..0xA0].iter_mut().zip(name.bytes()) {
        *place = letter.to_ascii_uppercase();
    }
    map[0xA2..0xA4].copy_from_slice(&id);
    map[0xA5..0xA7].copy_from_slice(b"2A");
    map[SECTOR_SIZE + 1] = 0xFF;
    data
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
            assert!(disk.to_image().unwrap() == image, "{tracks} tracks");
        }
    }

    #[test]
    fn d64_tracks_have_the_right_length() {
        let disk = Disk::from_image(&image(35)).unwrap();
        for (track, length) in [(1, 7692), (18, 7142), (25, 6666), (35, 6250)] {
            assert_eq!(disk.length((track - 1) * 2), length * 8);
        }
    }

    /// A .g64 file with room for `count` tracks. The first two entries share a short track.
    fn g64(count: u8) -> Vec<u8> {
        let mut file = b"GCR-1541\0".to_vec();
        file.extend([count, 4, 0]);
        let place = 12 + count as u32 * 8;
        file.extend([place.to_le_bytes(); 2].concat());
        file.resize(place as usize, 0);
        file.extend([3, 0, 0x11, 0x22, 0x33, 0]);
        file.extend(b"extra");
        file
    }

    #[test]
    fn g64_keeps_what_was_not_written() {
        for count in [HALF_TRACKS as u8, 70] {
            let mut disk = Disk::from_image(&g64(count)).unwrap();
            assert!(disk.to_image().unwrap() == g64(count));
            disk.set_bit(1, 7, false);
            disk.set_bit(83, 0, true);
            assert!(disk.changed());
            let image = disk.to_image().unwrap();
            assert!(image.windows(5).any(|bytes| bytes == b"extra"));
            // Half track 83 is new, at the slowest speed.
            assert_eq!(image[9], 84);

            let mut again = Disk::from_image(&image).unwrap();
            assert_eq!(again.tracks[0], [0x11, 0x22, 0x33]);
            assert_eq!(again.tracks[1], [0x10, 0x22, 0x33]);
            assert_eq!((again.tracks[83].len(), again.tracks[83][0]), (6250, 0x80));
            assert!(again.tracks[2].is_empty());

            // The new tracks have their own places now.
            again.set_bit(1, 0, true);
            let last = again.to_image().unwrap();
            assert_eq!(last.len(), image.len());
            again.mark_saved(last);
            assert!(!again.changed());
        }
    }

    #[test]
    fn other_files_are_refused() {
        assert!(Disk::from_image(&[0; 1000]).is_err());
        assert!(Disk::from_image(b"GCR-1541").is_err());
    }
}
