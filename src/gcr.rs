//! A .d64 disk image as the 1541's head sees it: GCR-encoded tracks, laid out the way
//! VICE's `fsimage_read_dxx_image` lays them out (same gaps, syncs and track skew), so a
//! drive reading them finds every sector at the same moment as in VICE.
//!
//! Derived from VICE 3.10's `gcr.c` and `fsimage-dxx.c` (Andreas Boose, Daniel Sladic, Kajtar
//! Zsolt; GPL-2.0-or-later, see NOTICE).
//!
//! Writes go into the GCR tracks; `writeback` decodes a track's sectors back into the image
//! (as VICE does when the head leaves a track or the image is detached).
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

/// Sectors per track by speed zone (zone 3 = tracks 1-17 ... zone 0 = tracks 31+).
const SECTORS: [usize; 4] = [17, 18, 19, 21];
/// Gap after each sector's data block, by zone.
const GAP: [usize; 4] = [9, 12, 17, 8];
/// Bytes on a track, by zone.
pub const TRACK_SIZE: [usize; 4] = [6250, 6666, 7142, 7692];
const HEADER_GAP: usize = 9;
const SYNC: usize = 5;
/// Sync, header, sync, data block: 5 + 10 + 5 + 325 (VICE's SECTOR_GCR_SIZE_WITH_HEADER
/// counts 335 without the second sync, which the step adds).
const SECTOR_GCR: usize = 335;

/// The 1541's half-tracks: 2 (track 1) to 84 (track 42).
pub const HALF_TRACKS: usize = 84;

const TO_GCR: [u8; 16] = [0x0a, 0x0b, 0x12, 0x13, 0x0e, 0x0f, 0x16, 0x17, 0x09, 0x19, 0x1a, 0x1b, 0x0d, 0x1d, 0x1e, 0x15];
const FROM_GCR: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 8, 0, 1, 0xff, 12, 4, 5, 0xff, 0xff, 2, 3, 0xff, 15, 6, 7, 0xff,
    9, 10, 11, 0xff, 13, 14, 0xff,
];

// VICE's fdc_err_t codes, as stored in a .d64's error bytes
const ERR_HEADER: u8 = 2;
const ERR_SYNC: u8 = 3;
const ERR_NOBLOCK: u8 = 4;
const ERR_DCHECK: u8 = 5;
const ERR_HCHECK: u8 = 9;
const ERR_ID: u8 = 11;

/// The speed zone of a track (1-based): 3 for tracks 1-17 ... 0 for 31 and up.
pub fn zone(track: usize) -> usize {
    (track < 31) as usize + (track < 25) as usize + (track < 18) as usize
}

pub fn sectors(track: usize) -> usize {
    SECTORS[zone(track)]
}

#[derive(Clone, Debug)]
pub struct GcrDisk {
    /// Index = half-track - 2.
    pub tracks: Vec<Vec<u8>>,
    /// The .d64 bytes (sector data, then the error bytes if the image had them).
    pub image: Vec<u8>,
    /// 35, 40 or 42.
    pub ntracks: usize,
    has_errors: bool,
    /// Half-tracks written to since the last writeback.
    dirty: Vec<bool>,
}

fn offset_of(track: usize, sector: usize) -> usize {
    (1..track).map(sectors).sum::<usize>() * 256 + sector * 256
}

fn four_to_gcr(src: &[u8], dst: &mut [u8]) {
    // 4 bytes = 8 nybbles = 40 bits = 5 bytes
    let mut bits: u64 = 0;
    for &b in &src[..4] {
        bits = bits << 10 | (TO_GCR[(b >> 4) as usize] as u64) << 5 | TO_GCR[(b & 15) as usize] as u64;
    }
    for (i, d) in dst[..5].iter_mut().enumerate() {
        *d = (bits >> (32 - 8 * i)) as u8;
    }
}

/// `gcr_convert_sector_to_GCR`: sync, header, header gap (left as it is), sync, data block.
fn sector_to_gcr(data: &[u8], out: &mut [u8], track: u8, sector: u8, id: (u8, u8), err: u8) {
    let idm = if err == ERR_ID { 0xff } else { 0 };
    let sync = if err == ERR_SYNC { 0x55 } else { 0xff };
    let mut p = 0;
    out[p..p + SYNC].fill(sync);
    p += SYNC;
    let mut chk = if err == ERR_HCHECK { 0xff } else { 0 };
    chk ^= sector ^ track ^ id.1 ^ id.0 ^ idm;
    let hdr = if err == ERR_HEADER { 0xff } else { 0x08 };
    four_to_gcr(&[hdr, chk, sector, track], &mut out[p..]);
    p += 5;
    four_to_gcr(&[id.1, id.0 ^ idm, 0x0f, 0x0f], &mut out[p..]);
    p += 5;
    p += HEADER_GAP;
    out[p..p + SYNC].fill(sync);
    p += SYNC;
    let mut chk = if err == ERR_DCHECK { 0xff } else { 0 };
    let mark = if err == ERR_NOBLOCK { 0x00 } else { 0x07 };
    four_to_gcr(&[mark, data[0], data[1], data[2]], &mut out[p..]);
    chk ^= data[0] ^ data[1] ^ data[2];
    p += 5;
    let mut d = 3;
    for _ in 0..63 {
        chk ^= data[d] ^ data[d + 1] ^ data[d + 2] ^ data[d + 3];
        four_to_gcr(&data[d..d + 4], &mut out[p..]);
        d += 4;
        p += 5;
    }
    four_to_gcr(&[data[255], chk ^ data[255], 0, 0], &mut out[p..]);
}

impl GcrDisk {
    pub fn from_d64(image: &[u8]) -> Result<GcrDisk, String> {
        let (ntracks, has_errors) = match image.len() {
            174_848 => (35, false),
            175_531 => (35, true),
            196_608 => (40, false),
            197_376 => (40, true),
            205_312 => (42, false),
            206_114 => (42, true),
            n => return Err(format!("not a .d64 image ({} bytes)", n)),
        };
        let mut d = GcrDisk {
            tracks: vec![Vec::new(); HALF_TRACKS],
            image: image.to_vec(),
            ntracks,
            has_errors,
            dirty: vec![false; HALF_TRACKS],
        };
        d.encode_all();
        Ok(d)
    }

    fn error_code(&self, track: usize, sector: usize) -> u8 {
        if !self.has_errors {
            return 0;
        }
        let blocks = (1..=self.ntracks).map(sectors).sum::<usize>() * 256;
        self.image[blocks + offset_of(track, sector) / 256]
    }

    fn encode_all(&mut self) {
        let bam = offset_of(18, 0);
        let id = (self.image[bam + 0xa2], self.image[bam + 0xa3]);
        let mut trackoffset = 0usize;
        for track in 1..=HALF_TRACKS / 2 {
            let z = zone(track);
            let size = TRACK_SIZE[z];
            let mut t = vec![0x55u8; size];
            if track <= self.ntracks {
                let mut tmp = vec![0x55u8; size];
                let step = SECTOR_GCR + HEADER_GAP + GAP[z] + SYNC * 2;
                let mut p = 0;
                for sector in 0..SECTORS[z] {
                    let off = offset_of(track, sector);
                    let data: [u8; 256] = self.image[off..off + 256].try_into().unwrap();
                    let err = self.error_code(track, sector);
                    sector_to_gcr(&data, &mut tmp[p..], track as u8, sector as u8, id, err);
                    p += step;
                }
                trackoffset += p - GAP[z];
                trackoffset += size * 100 / 270;
                trackoffset %= size;
                t[trackoffset..].copy_from_slice(&tmp[..size - trackoffset]);
                t[..trackoffset].copy_from_slice(&tmp[size - trackoffset..]);
            }
            self.tracks[track * 2 - 2] = t;
            self.tracks[track * 2 - 1] = vec![0; size];
        }
    }

    pub fn mark_dirty(&mut self, half_track: usize) {
        self.dirty[half_track - 2] = true;
    }

    /// Decode the sectors of a written half-track back into the image (only full tracks of
    /// the image; a sector that does not decode is left as it was).
    pub fn writeback(&mut self, half_track: usize) {
        if !self.dirty[half_track - 2] {
            return;
        }
        self.dirty[half_track - 2] = false;
        if half_track & 1 == 1 || half_track / 2 > self.ntracks {
            return;
        }
        let track = half_track / 2;
        let raw = &self.tracks[half_track - 2];
        let mut found = vec![];
        for sector in 0..sectors(track) {
            if let Some(data) = read_sector(raw, track as u8, sector as u8) {
                found.push((sector, data));
            }
        }
        for (sector, data) in found {
            let off = offset_of(track, sector);
            self.image[off..off + 256].copy_from_slice(&data);
        }
    }

    pub fn writeback_all(&mut self) {
        for ht in 2..2 + HALF_TRACKS {
            self.writeback(ht);
        }
    }

    /// A sector of the image (after `writeback`).
    pub fn sector(&self, track: usize, sector: usize) -> &[u8] {
        let off = offset_of(track, sector);
        &self.image[off..off + 256]
    }
}

/// A freshly formatted 35-track .d64 (as `NEW"name,id"` leaves it): BAM and an empty
/// directory on track 18, every other block free. `name` is PETSCII (lower case ASCII
/// letters are the C64's upper case).
pub fn format_d64(name: &[u8], id: [u8; 2]) -> Vec<u8> {
    let mut img = vec![0u8; 174_848];
    let bam = offset_of(18, 0);
    img[bam..bam + 4].copy_from_slice(&[18, 1, 0x41, 0]);
    for track in 1..=35 {
        let n = sectors(track);
        let e = bam + 4 * track;
        img[e] = n as u8;
        for s in 0..n {
            img[e + 1 + s / 8] |= 1 << (s % 8);
        }
    }
    img[bam + 0x90..bam + 0xab].fill(0xa0);
    let name = &name[..name.len().min(16)];
    img[bam + 0x90..bam + 0x90 + name.len()].copy_from_slice(name);
    img[bam + 0xa2..bam + 0xa4].copy_from_slice(&id);
    img[bam + 0xa5..bam + 0xa7].copy_from_slice(b"2A");
    let dir = offset_of(18, 1);
    img[dir + 1] = 0xff;
    allocate(&mut img, 18, 0);
    allocate(&mut img, 18, 1);
    img
}

fn is_free(img: &[u8], track: usize, sector: usize) -> bool {
    img[offset_of(18, 0) + 4 * track + 1 + sector / 8] & 1 << (sector % 8) != 0
}

fn allocate(img: &mut [u8], track: usize, sector: usize) {
    let e = offset_of(18, 0) + 4 * track;
    img[e + 1 + sector / 8] &= !(1 << (sector % 8));
    img[e] -= 1;
}

/// The next free block for a file, the way the DOS picks them: on the same track 10
/// sectors on, else on the next track away from the directory (17 down to 1, then 19 up).
fn next_free(img: &[u8], from: Option<(usize, usize)>) -> Option<(usize, usize)> {
    let order: Vec<usize> = (1..=17).rev().chain(19..=35).collect();
    let start = from.map_or(0, |(t, _)| order.iter().position(|&x| x == t).unwrap());
    for (i, &t) in order.iter().enumerate().skip(start) {
        let n = sectors(t);
        let first = match from {
            Some((ft, fs)) if i == start && ft == t => fs + 10,
            _ => 0,
        };
        for k in 0..n {
            let s = (first + k) % n;
            if is_free(img, t, s) {
                return Some((t, s));
            }
        }
    }
    None
}

/// Write `data` (load address first) as a PRG file named `name` (PETSCII) into the
/// first free entry of a .d64's first directory block (8 files at most).
pub fn add_prg(img: &mut [u8], name: &[u8], data: &[u8]) -> Result<(), String> {
    let dir = offset_of(18, 1);
    let slot = (0..8).find(|&i| img[dir + 32 * i + 2] == 0).ok_or("directory block full")?;
    let mut blocks = vec![];
    let mut at = None;
    for _ in 0..data.len().div_ceil(254).max(1) {
        let b = next_free(img, at).ok_or("disk full")?;
        allocate(img, b.0, b.1);
        blocks.push(b);
        at = Some(b);
    }
    for (i, (&(t, s), chunk)) in blocks.iter().zip(data.chunks(254).chain([&[][..]])).enumerate() {
        let off = offset_of(t, s);
        let link = match blocks.get(i + 1) {
            Some(&(nt, ns)) => [nt as u8, ns as u8],
            None => [0, chunk.len() as u8 + 1],
        };
        img[off..off + 2].copy_from_slice(&link);
        img[off + 2..off + 2 + chunk.len()].copy_from_slice(chunk);
    }
    let e = dir + 32 * slot;
    img[e + 2] = 0x82;
    img[e + 3] = blocks[0].0 as u8;
    img[e + 4] = blocks[0].1 as u8;
    img[e + 5..e + 21].fill(0xa0);
    let name = &name[..name.len().min(16)];
    img[e + 5..e + 5 + name.len()].copy_from_slice(name);
    img[e + 30] = blocks.len() as u8;
    img[e + 31] = (blocks.len() >> 8) as u8;
    Ok(())
}

/// A directory entry of a .d64.
#[derive(Clone, Debug, PartialEq)]
pub struct DirEntry {
    /// PETSCII, without the $A0 padding.
    pub name: Vec<u8>,
    /// The type byte ($82 = PRG, closed).
    pub kind: u8,
    pub track: u8,
    pub sector: u8,
    pub blocks: u16,
}

/// The files in a .d64's directory (entries with the "closed" bit), in order.
pub fn directory(img: &[u8]) -> Vec<DirEntry> {
    let mut out = vec![];
    let (mut t, mut s) = (18usize, 1usize);
    for _ in 0..19 {
        if t == 0 || t > 35 || s >= sectors(t) {
            break;
        }
        let dir = offset_of(t, s);
        for i in 0..8 {
            let e = dir + 32 * i;
            if img[e + 2] & 0x80 != 0 {
                let n = &img[e + 5..e + 21];
                let len = n.iter().position(|&b| b == 0xa0).unwrap_or(16);
                out.push(DirEntry {
                    name: n[..len].to_vec(),
                    kind: img[e + 2],
                    track: img[e + 3],
                    sector: img[e + 4],
                    blocks: u16::from_le_bytes([img[e + 30], img[e + 31]]),
                });
            }
        }
        (t, s) = (img[dir] as usize, img[dir + 1] as usize);
    }
    out
}

/// The contents of the file `name` (following its block chain).
pub fn read_file(img: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    let e = directory(img).into_iter().find(|e| e.name == name)?;
    read_chain(img, e.track as usize, e.sector as usize)
}

/// The bytes of a block chain starting at `track`/`sector`.
pub fn read_chain(img: &[u8], mut track: usize, mut sector: usize) -> Option<Vec<u8>> {
    let mut out = vec![];
    for _ in 0..800 {
        if track == 0 || track > 35 || sector >= sectors(track) {
            return None;
        }
        let off = offset_of(track, sector);
        if img[off] == 0 {
            let last = (img[off + 1] as usize + 1).clamp(2, 256);
            out.extend_from_slice(&img[off + 2..off + last]);
            return Some(out);
        }
        out.extend_from_slice(&img[off + 2..off + 256]);
        (track, sector) = (img[off] as usize, img[off + 1] as usize);
    }
    None
}

/// Bit `i` of a track (wrapping around).
fn bit(raw: &[u8], i: usize) -> u8 {
    let i = i % (raw.len() * 8);
    (raw[i >> 3] >> (7 - (i & 7))) & 1
}

/// The position just after the next sync (10 or more 1-bits) at or after bit `from`,
/// searching at most one revolution.
fn after_sync(raw: &[u8], from: usize) -> Option<usize> {
    let n = raw.len() * 8;
    let mut ones = 0;
    let mut i = from;
    while i < from + 2 * n {
        if bit(raw, i) == 1 {
            ones += 1;
        } else {
            if ones >= 10 {
                return Some(i);
            }
            ones = 0;
        }
        i += 1;
    }
    None
}

fn gcr_bytes(raw: &[u8], at: usize, count: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(count);
    let mut pos = at;
    for _ in 0..count {
        let mut hi = 0u8;
        let mut lo = 0u8;
        for _ in 0..5 {
            hi = hi << 1 | bit(raw, pos);
            pos += 1;
        }
        for _ in 0..5 {
            lo = lo << 1 | bit(raw, pos);
            pos += 1;
        }
        let (h, l) = (FROM_GCR[hi as usize], FROM_GCR[lo as usize]);
        if h == 0xff || l == 0xff {
            return None;
        }
        out.push(h << 4 | l);
    }
    Some(out)
}

/// Find a sector's header, then its data block, and return the data if the block's mark
/// and checksum are good.
pub fn read_sector(raw: &[u8], track: u8, sector: u8) -> Option<[u8; 256]> {
    let n = raw.len() * 8;
    let mut pos = 0;
    while pos < n {
        let s = after_sync(raw, pos)?;
        if s >= pos + n + 80 {
            return None;
        }
        if gcr_bytes(raw, s, 8).is_some_and(|h| h[0] == 0x08 && h[2] == sector && h[3] == track) {
            let d = after_sync(raw, s + 80)?;
            let b = gcr_bytes(raw, d, 258)?;
            if b[0] != 0x07 {
                return None;
            }
            let chk = b[1..257].iter().fold(0u8, |a, &x| a ^ x);
            if chk != b[257] {
                return None;
            }
            return b[1..257].try_into().ok();
        }
        pos = s + 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_d64() -> Vec<u8> {
        let mut img = vec![0u8; 174_848];
        for (i, b) in img.iter_mut().enumerate() {
            *b = (i * 7 + i / 256) as u8;
        }
        let bam = offset_of(18, 0);
        img[bam + 0xa2] = b'A';
        img[bam + 0xa3] = b'B';
        img
    }

    #[test]
    fn track_sizes_and_layout_match_vice() {
        let d = GcrDisk::from_d64(&blank_d64()).unwrap();
        assert_eq!(d.tracks[0].len(), 7692);
        assert_eq!(d.tracks[1].len(), 7692);
        assert!(d.tracks[1].iter().all(|&b| b == 0), "odd half-tracks are empty");
        assert_eq!(d.tracks[34 * 2].len(), 6250);
        assert!(d.tracks[35 * 2].iter().all(|&b| b == 0x55), "track 36 is unformatted on a 35-track image");
        // track 1: the copy starts at the skew offset (21 sectors written, minus the gap,
        // plus the step time), with the first sector's sync there
        let size = 7692;
        let first = (21 * (335 + 9 + 8 + 10) - 8 + size * 100 / 270) % size;
        assert_eq!(&d.tracks[0][first..first + 5], &[0xff; 5]);
    }

    #[test]
    fn every_sector_decodes_back() {
        let img = blank_d64();
        let d = GcrDisk::from_d64(&img).unwrap();
        for track in 1..=35 {
            for s in 0..sectors(track) {
                let got = read_sector(&d.tracks[track * 2 - 2], track as u8, s as u8)
                    .unwrap_or_else(|| panic!("{}/{} not found", track, s));
                let off = offset_of(track, s);
                assert_eq!(&got[..], &img[off..off + 256], "{}/{}", track, s);
            }
        }
    }

    #[test]
    fn header_checksum_includes_the_disk_id() {
        let d = GcrDisk::from_d64(&blank_d64()).unwrap();
        let raw = &d.tracks[17 * 2];
        let s = after_sync(raw, 0).unwrap();
        let h = gcr_bytes(raw, s, 8).unwrap();
        assert_eq!(h[0], 0x08);
        assert_eq!(h[1], h[2] ^ h[3] ^ b'A' ^ b'B');
        assert_eq!((h[4], h[5]), (b'B', b'A'), "id2 comes first");
    }

    #[test]
    fn written_files_read_back() {
        let mut img = format_d64(b"TEST", *b"AB");
        let big: Vec<u8> = (0..1000).map(|i| (i * 13) as u8).collect();
        add_prg(&mut img, b"BIG", &big).unwrap();
        add_prg(&mut img, b"ONE", &[1, 8, 42]).unwrap();
        assert_eq!(read_file(&img, b"BIG").unwrap(), big);
        assert_eq!(read_file(&img, b"ONE").unwrap(), [1, 8, 42]);
        assert!(read_file(&img, b"NONE").is_none());
        let bam = offset_of(18, 0);
        // 664 blocks free on a new disk, minus 4 + 1
        let free: usize = (1..=35).filter(|&t| t != 18).map(|t| img[bam + 4 * t] as usize).sum();
        assert_eq!(free, 664 - 5);
        assert_eq!(&img[offset_of(18, 1) + 3..offset_of(18, 1) + 5], &[17, 0]);
        assert_eq!(&img[offset_of(17, 0)..offset_of(17, 0) + 2], &[17, 10], "the next block 10 sectors on");
    }
}
