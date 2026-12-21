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
/// VICE's `From_GCR_conv_data`: codes that are not GCR read as 0.
const FROM_GCR: [u8; 32] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 1, 0, 12, 4, 5, 0, 0, 2, 3, 0, 15, 6, 7, 0, 9, 10, 11, 0, 13, 14, 0];

// VICE's fdc_err_t codes, as stored in a .d64's error bytes
pub const ERR_OK: u8 = 1;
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

/// The tracks of a .d64 of `len` bytes and whether it has error bytes: 35 to 42 tracks,
/// each with or without them, as VICE's image probe walks them.
pub fn geometry(len: usize) -> Option<(usize, bool)> {
    (35..=42).find_map(|t| {
        let n = (1..=t).map(sectors).sum::<usize>();
        match len {
            l if l == n * 256 => Some((t, false)),
            l if l == n * 257 => Some((t, true)),
            _ => None,
        }
    })
}

#[derive(Clone, Debug)]
pub struct GcrDisk {
    /// Index = half-track - 2.
    pub tracks: Vec<Vec<u8>>,
    /// The .d64 bytes (sector data, then the error bytes if the image had them).
    pub image: Vec<u8>,
    /// 35 to 42.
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
        let (ntracks, has_errors) =
            geometry(image.len()).ok_or_else(|| format!("not a .d64 image ({} bytes)", image.len()))?;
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

    /// Decode a written half-track back into the image, as VICE's
    /// `fsimage_dxx_write_half_track`: the half-track goes to track `half_track / 2`, every
    /// sector is written with what `decode_sector` gives (zeros where it found no header or
    /// no data), and its status goes into the error bytes, which are added to the image
    /// when a sector fails and it had none. Tracks beyond the image are not kept (VICE asks
    /// whether to extend it; r65 never does).
    pub fn writeback(&mut self, half_track: usize) {
        if !self.dirty[half_track - 2] {
            return;
        }
        self.dirty[half_track - 2] = false;
        let track = half_track / 2;
        if track > self.ntracks {
            return;
        }
        let raw = &self.tracks[half_track - 2];
        let decoded: Vec<_> = (0..sectors(track)).map(|s| decode_sector(raw, s as u8)).collect();
        let blocks = (1..=self.ntracks).map(sectors).sum::<usize>();
        if !self.has_errors && decoded.iter().any(|&(_, e)| e != ERR_OK) {
            self.image.resize(blocks * 257, ERR_OK);
            self.has_errors = true;
        }
        for (sector, (data, err)) in decoded.into_iter().enumerate() {
            let off = offset_of(track, sector);
            self.image[off..off + 256].copy_from_slice(&data);
            if self.has_errors {
                self.image[blocks * 256 + off / 256] = err;
            }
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
/// first free entry of a .d64's first directory block (8 files at most), its blocks on
/// tracks 1 to 35. A file that does not fit leaves the image as it was.
pub fn add_prg(img: &mut [u8], name: &[u8], data: &[u8]) -> Result<(), String> {
    geometry(img.len()).ok_or_else(|| format!("not a .d64 image ({} bytes)", img.len()))?;
    let dir = offset_of(18, 1);
    let slot = (0..8).find(|&i| img[dir + 32 * i + 2] == 0).ok_or("directory block full")?;
    let bam = offset_of(18, 0);
    let saved = img[bam..bam + 256].to_vec();
    let mut blocks = vec![];
    let mut at = None;
    for _ in 0..data.len().div_ceil(254).max(1) {
        let Some(b) = next_free(img, at) else {
            img[bam..bam + 256].copy_from_slice(&saved);
            return Err("disk full".into());
        };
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

/// Whether `track`/`sector` is a block of an image of `ntracks` tracks.
fn in_image(ntracks: usize, track: usize, sector: usize) -> bool {
    (1..=ntracks).contains(&track) && sector < sectors(track)
}

/// The files in a .d64's directory (entries with the "closed" bit), in order. The
/// directory chain ends at a link out of the image or back to a block already read; an
/// image of no .d64 size has none.
pub fn directory(img: &[u8]) -> Vec<DirEntry> {
    let mut out = vec![];
    let Some((ntracks, _)) = geometry(img.len()) else {
        return out;
    };
    let mut seen = std::collections::HashSet::new();
    let (mut t, mut s) = (18usize, 1usize);
    while in_image(ntracks, t, s) && seen.insert((t, s)) {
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

/// The bytes of a block chain starting at `track`/`sector` (None for a link out of the
/// image, a chain that comes back to a block, or an image of no .d64 size).
pub fn read_chain(img: &[u8], mut track: usize, mut sector: usize) -> Option<Vec<u8>> {
    let (ntracks, _) = geometry(img.len())?;
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    loop {
        if !in_image(ntracks, track, sector) || !seen.insert((track, sector)) {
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
}

/// Bit `i` of a track (wrapping around).
fn bit(raw: &[u8], i: usize) -> u8 {
    let i = i % (raw.len() * 8);
    (raw[i >> 3] >> (7 - (i & 7))) & 1
}

/// VICE's `gcr_find_sync`: the position of the first 0-bit after ten or more 1-bits,
/// looking at most `limit` bits from `from` (wrapping around the track).
fn find_sync(raw: &[u8], from: usize, limit: usize) -> Option<usize> {
    let n = raw.len() * 8;
    if n == 0 {
        return None;
    }
    let mut ones = 0;
    for k in 0..limit {
        let i = (from + k) % n;
        if bit(raw, i) == 1 {
            ones += 1;
        } else if ones >= 10 {
            return Some(i);
        } else {
            ones = 0;
        }
    }
    None
}

/// `count` bytes from the GCR bits at `at` (wrapping); codes that are not GCR read as 0.
fn gcr_bytes(raw: &[u8], at: usize, count: usize) -> Vec<u8> {
    let mut pos = at;
    let mut nybble = || {
        let mut c = 0;
        for _ in 0..5 {
            c = c << 1 | bit(raw, pos);
            pos += 1;
        }
        FROM_GCR[c as usize]
    };
    (0..count).map(|_| nybble() << 4 | nybble()).collect()
}

/// VICE's `gcr_find_sector_header`: the first sync, going round the track once, followed
/// by a header ($08) for `sector`. Its position and the track the header names, or
/// the FDC status (3 without any sync, 2 without that header).
fn find_header(raw: &[u8], sector: u8) -> Result<(usize, u8), u8> {
    let n = raw.len() * 8;
    let first = find_sync(raw, 0, n).ok_or(ERR_SYNC)?;
    let mut p = first;
    loop {
        let h = gcr_bytes(raw, p, 4);
        if h[0] == 0x08 && h[2] == sector {
            return Ok((p, h[3]));
        }
        p = find_sync(raw, p, n).filter(|&q| q != first).ok_or(ERR_HEADER)?;
    }
}

/// A sector of a GCR track as VICE's `gcr_read_sector` reads it: the header is found by
/// its sector number alone (track, checksum and ID are not checked), the data block at
/// the next sync within 500 bytes. Returns the data and VICE's FDC status: `ERR_OK`, 2
/// (no header), 3 (no sync; the data are zeros for these two), 4 (no data block mark) or
/// 5 (checksum).
pub fn decode_sector(raw: &[u8], sector: u8) -> ([u8; 256], u8) {
    let mut data = [0u8; 256];
    let header = match find_header(raw, sector) {
        Ok((p, _)) => p,
        Err(e) => return (data, e),
    };
    let Some(d) = find_sync(raw, header, 500 * 8) else {
        return (data, ERR_SYNC);
    };
    let b = gcr_bytes(raw, d, 260);
    data.copy_from_slice(&b[1..257]);
    let chk = data.iter().fold(b[257], |a, &x| a ^ x);
    let err = if b[0] != 0x07 {
        ERR_NOBLOCK
    } else if chk != 0 {
        ERR_DCHECK
    } else {
        ERR_OK
    };
    (data, err)
}

/// A sector's data if `decode_sector` reads it without an error and its header names
/// `track`.
pub fn read_sector(raw: &[u8], track: u8, sector: u8) -> Option<[u8; 256]> {
    let (_, t) = find_header(raw, sector).ok()?;
    let (data, err) = decode_sector(raw, sector);
    (err == ERR_OK && t == track).then_some(data)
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
        let s = find_sync(raw, 0, raw.len() * 8).unwrap();
        let h = gcr_bytes(raw, s, 8);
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

    #[test]
    fn every_geometry_vice_knows_is_a_d64() {
        for t in 35..=42 {
            let n: usize = (1..=t).map(sectors).sum();
            assert_eq!(geometry(n * 256), Some((t, false)));
            assert_eq!(geometry(n * 257), Some((t, true)));
        }
        assert_eq!(geometry(179_200), Some((36, false)));
        assert_eq!(geometry(0), None);
        assert!(GcrDisk::from_d64(&vec![0; 179_200]).is_ok());
    }

    fn with_errors(img: &[u8], at: (usize, usize), code: u8) -> Vec<u8> {
        let mut v = img.to_vec();
        v.resize(683 * 257, ERR_OK);
        v[683 * 256 + offset_of(at.0, at.1) / 256] = code;
        v
    }

    #[test]
    fn a_sector_written_good_again_loses_its_error() {
        let clean = blank_d64();
        let mut d = GcrDisk::from_d64(&with_errors(&clean, (17, 0), ERR_DCHECK)).unwrap();
        let good = GcrDisk::from_d64(&clean).unwrap();
        assert_eq!(decode_sector(&d.tracks[32], 0).1, ERR_DCHECK);
        d.tracks[32] = good.tracks[32].clone();
        d.mark_dirty(34);
        d.writeback(34);
        assert_eq!(d.image[683 * 256 + offset_of(17, 0) / 256], ERR_OK);
        assert_eq!(d.image[..683 * 256], clean[..]);
    }

    #[test]
    fn an_erased_track_writes_zeros_and_errors() {
        let clean = blank_d64();
        let mut d = GcrDisk::from_d64(&clean).unwrap();
        d.tracks[2].fill(0x55);
        d.mark_dirty(4);
        d.writeback(4);
        assert_eq!(d.image.len(), 683 * 257, "the error bytes are added");
        let (a, b) = (offset_of(2, 0), offset_of(3, 0));
        assert!(d.image[a..b].iter().all(|&x| x == 0));
        assert!(d.image[683 * 256 + a / 256..683 * 256 + b / 256].iter().all(|&e| e == ERR_SYNC));
        assert_eq!(d.image[683 * 256], ERR_OK, "track 1 untouched");
        assert_eq!(d.image[..a], clean[..a]);
    }

    #[test]
    fn a_half_track_and_a_header_naming_another_track_go_where_vice_puts_them() {
        let mut other = blank_d64();
        other[offset_of(1, 0)] = 42;
        other[offset_of(2, 0)] = 43;
        let o = GcrDisk::from_d64(&other).unwrap();
        let mut d = GcrDisk::from_d64(&blank_d64()).unwrap();
        d.tracks[1] = o.tracks[0].clone(); // half-track 3 = track 1
        d.mark_dirty(3);
        d.writeback(3);
        assert_eq!(d.sector(1, 0)[0], 42);
        d.tracks[0] = o.tracks[2].clone(); // track 2's sectors on track 1
        d.mark_dirty(2);
        d.writeback(2);
        assert_eq!(d.sector(1, 0)[0], 43);
    }

    #[test]
    fn damaged_directories_and_chains_end() {
        assert!(directory(&[]).is_empty());
        assert!(read_chain(&[], 1, 0).is_none());
        let mut img = format_d64(b"T", *b"AB");
        add_prg(&mut img, b"ONE", &[1, 8, 42]).unwrap();
        let dir = offset_of(18, 1);
        img[dir..dir + 2].copy_from_slice(&[18, 1]);
        assert_eq!(directory(&img).len(), 1);
        let blk = offset_of(17, 0);
        img[blk..blk + 2].copy_from_slice(&[17, 0]);
        assert!(read_file(&img, b"ONE").is_none());
        // a file on track 40 of a 40-track image
        let mut img = format_d64(b"T", *b"AB");
        img.resize(768 * 256, 0);
        let e = dir + 2;
        img[e..e + 3].copy_from_slice(&[0x82, 40, 0]);
        img[e + 3..e + 19].fill(0xa0);
        img[e + 3] = b'X';
        let b = offset_of(40, 0);
        img[b..b + 5].copy_from_slice(&[0, 4, 1, 8, 7]);
        assert_eq!(read_file(&img, b"X").unwrap(), [1, 8, 7]);
    }

    #[test]
    fn a_file_too_big_leaves_the_disk_as_it_was() {
        let mut img = format_d64(b"T", *b"AB");
        let before = img.clone();
        assert!(add_prg(&mut img, b"BIG", &vec![0; 664 * 254 + 1]).is_err());
        assert_eq!(img, before);
        add_prg(&mut img, b"SMALL", &[1, 8, 0]).unwrap();
        assert!(add_prg(&mut [], b"X", &[1, 8]).is_err());
    }
}
