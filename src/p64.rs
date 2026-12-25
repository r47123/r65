//! .p64 disk images: every flux pulse of a track with its place (in 16 MHz cycles, 3,200,000
//! to a turn) and its strength, range coded. Read only: a drive writes into the pulses in
//! memory, but r65 writes no .p64 files.
//!
//! The decoder is translated to Rust, and cut down to reading one side, from the P64
//! reference implementation in VICE (`lib/p64/p64.c`), whose notice stays with it:
//!
//! > P64 reference implementation by Benjamin 'BeRo' Rosseaux.
//! > Copyright (c) 2011-2012, Benjamin Rosseaux
//! >
//! > This software is provided 'as-is', without any express or implied warranty. In no event
//! > will the authors be held liable for any damages arising from the use of this software.
//! >
//! > Permission is granted to anyone to use this software for any purpose, including
//! > commercial applications, and to alter it and redistribute it freely, subject to the
//! > following restrictions:
//! >
//! > 1. The origin of this software must not be misrepresented; you must not claim that you
//! >    wrote the original software. If you use this software in a product, an acknowledgment
//! >    in the product documentation would be appreciated but is not required.
//! > 2. Altered source versions must be plainly marked as such, and must not be
//! >    misrepresented as being the original software.
//! > 3. This notice may not be removed or altered from any source distribution.
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

/// 16 MHz cycles in a turn of the disk (300 rpm).
pub(crate) const TURN: u32 = 3_200_000;

/// A flux pulse: its place on the track and its strength (`u32::MAX` = always read).
pub(crate) type Pulse = (u32, u32);

/// The most pulses an image may have: three times what 84 half-tracks hold at the 1541's
/// highest density. They compress so well that a small file could claim gigabytes.
const MOST: u32 = 16_000_000;

pub(crate) const MAGIC: &[u8] = b"P64-1541";

struct RangeDecoder<'a> {
    data: std::slice::Iter<'a, u8>,
    code: u32,
    low: u32,
    high: u32,
}

impl<'a> RangeDecoder<'a> {
    fn new(data: &'a [u8]) -> Self {
        let mut d = RangeDecoder { data: data.iter(), code: 0, low: 0, high: u32::MAX };
        for _ in 0..4 {
            d.shift();
        }
        d
    }

    /// The next byte into the code (zeros after the end).
    fn shift(&mut self) {
        self.code = self.code << 8 | *self.data.next().unwrap_or(&0) as u32;
    }

    fn bit(&mut self, p: &mut u16) -> u32 {
        let middle = self.low + ((self.high - self.low) >> 12) * *p as u32;
        let bit = self.code <= middle;
        if bit {
            *p += (0xfff - *p) >> 4;
            self.high = middle;
        } else {
            *p -= *p >> 4;
            self.low = middle + 1;
        }
        while (self.low ^ self.high) & 0xff00_0000 == 0 {
            self.low <<= 8;
            self.high = self.high << 8 | 0xff;
            self.shift();
        }
        bit as u32
    }
}

/// The probabilities of a 32-bit number: each byte's bits, given that byte of the number
/// before and the bits already read.
struct Number {
    p: Vec<u16>,
    before: [usize; 4],
}

impl Number {
    fn new() -> Self {
        Number { p: vec![2048; 4 * 65536], before: [0; 4] }
    }

    fn read(&mut self, d: &mut RangeDecoder) -> u32 {
        let mut n = 0;
        for i in 0..4 {
            let mut context = 1usize;
            for _ in 0..8 {
                let at = (self.before[i] << 8 | context) & 0xffff;
                context = context << 1 | d.bit(&mut self.p[i << 16 | at]) as usize;
            }
            self.before[i] = context & 0xff;
            n |= (self.before[i] as u32) << (8 * i);
        }
        n
    }
}

/// A flag's probabilities, by the flag before.
struct Flag([u16; 2], usize);

impl Flag {
    fn read(&mut self, d: &mut RangeDecoder) -> bool {
        self.1 = d.bit(&mut self.0[self.1]) as usize;
        self.1 != 0
    }
}

fn dword(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().unwrap()))
}

/// The pulses of one track's chunk, in the order of their places.
fn track(chunk: &[u8]) -> Option<Vec<Pulse>> {
    let (count, size) = (dword(chunk, 0)?, dword(chunk, 4)? as usize);
    if size == 0 {
        return (count == 0).then(Vec::new);
    }
    if count > TURN {
        return None; // more pulses than places
    }
    let mut d = RangeDecoder::new(chunk.get(8..8usize.checked_add(size)?)?);
    let (mut places, mut strengths) = (Number::new(), Number::new());
    let (mut moved, mut changed) = (Flag([2048; 2], 0), Flag([2048; 2], 0));
    let (mut step, mut place, mut strength) = (0u32, 0u32, 0u32);
    let mut pulses = Vec::new();
    for _ in 0..count {
        if moved.read(&mut d) {
            step = places.read(&mut d);
            if step == 0 {
                return None; // ends before its last pulse
            }
        }
        place = place.wrapping_add(step);
        if changed.read(&mut d) {
            strength = strength.wrapping_add(strengths.read(&mut d));
        }
        pulses.push((place % TURN, strength));
    }
    // two pulses at one place: the later one counts
    pulses.reverse();
    pulses.sort_by_key(|p| p.0);
    pulses.dedup_by_key(|p| p.0);
    Some(pulses)
}

/// CRC-32 (reflected, polynomial $EDB88320), as in PNG.
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| {
        (0..8).fold(c ^ b as u32, |c, _| if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 })
    })
}

/// The pulses of half-tracks 2 to 2 + `half_tracks` - 1 of the first side.
pub(crate) fn read(image: &[u8], half_tracks: usize) -> Result<Vec<Vec<Pulse>>, String> {
    let bad = |what: &str| format!("a .p64 image {what}");
    let head = |n: usize| dword(image, 8 + 4 * n).ok_or_else(|| bad("cut off in its header"));
    if !image.starts_with(MAGIC) || head(0)? != 0 {
        return Err(bad("of an unknown version"));
    }
    let (size, sum) = (head(2)? as usize, head(3)?);
    let body = image.get(24..).and_then(|b| b.get(..size)).ok_or_else(|| bad("cut off"))?;
    if crc32(body) != sum {
        return Err(bad("with a wrong checksum"));
    }
    let mut tracks = vec![Vec::new(); half_tracks];
    let (mut at, mut pulses) = (0, 0u32);
    while at < body.len() {
        let (len, sum) = dword(body, at + 4).zip(dword(body, at + 8)).ok_or_else(|| bad("with half a chunk"))?;
        let (id, from) = (&body[at..at + 4], at + 12);
        let chunk = body.get(from..).and_then(|b| b.get(..len as usize)).ok_or_else(|| bad("with a chunk cut off"))?;
        if chunk.is_empty() && sum != 0 || !chunk.is_empty() && crc32(chunk) != sum {
            return Err(bad("with a chunk's checksum wrong"));
        }
        if id.starts_with(b"HTP") && !chunk.is_empty() && (2..2 + half_tracks).contains(&(id[3] as usize)) {
            pulses = pulses.saturating_add(dword(chunk, 0).unwrap_or(0));
            if pulses > MOST {
                return Err(bad("with more pulses than a disk can hold"));
            }
            tracks[id[3] as usize - 2] = track(chunk).ok_or_else(|| bad("with a track that does not decode"))?;
        }
        at = from + len as usize;
    }
    Ok(tracks)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The other half of `RangeDecoder`.
    struct RangeEncoder {
        out: Vec<u8>,
        low: u32,
        high: u32,
    }

    impl RangeEncoder {
        fn bit(&mut self, p: &mut u16, bit: bool) {
            let middle = self.low + ((self.high - self.low) >> 12) * *p as u32;
            if bit {
                *p += (0xfff - *p) >> 4;
                self.high = middle;
            } else {
                *p -= *p >> 4;
                self.low = middle + 1;
            }
            while (self.low ^ self.high) & 0xff00_0000 == 0 {
                self.out.push((self.low >> 24) as u8);
                self.low <<= 8;
                self.high = self.high << 8 | 0xff;
            }
        }

        fn number(&mut self, m: &mut Number, n: u32) {
            for (i, b) in n.to_le_bytes().into_iter().enumerate() {
                let mut context = 1usize;
                for k in (0..8).rev() {
                    let bit = b >> k & 1;
                    self.bit(&mut m.p[i << 16 | m.before[i] << 8 | context], bit != 0);
                    context = context << 1 | bit as usize;
                }
                m.before[i] = b as usize;
            }
        }

        fn flag(&mut self, f: &mut Flag, v: bool) {
            self.bit(&mut f.0[f.1], v);
            f.1 = v as usize;
        }
    }

    fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let sum = if data.is_empty() { 0 } else { crc32(data) };
        [&id[..], &(data.len() as u32).to_le_bytes(), &sum.to_le_bytes(), data].concat()
    }

    fn track_chunk(half_track: u8, pulses: &[Pulse]) -> Vec<u8> {
        let mut e = RangeEncoder { out: vec![], low: 0, high: u32::MAX };
        let (mut places, mut strengths) = (Number::new(), Number::new());
        let (mut moved, mut changed) = (Flag([2048; 2], 0), Flag([2048; 2], 0));
        let (mut step, mut place, mut strength) = (0, 0, 0u32);
        for &(p, s) in pulses {
            let d = p - place;
            e.flag(&mut moved, d != step);
            if d != step {
                e.number(&mut places, d);
            }
            e.flag(&mut changed, s != strength);
            if s != strength {
                e.number(&mut strengths, s.wrapping_sub(strength));
            }
            (step, place, strength) = (d, p, s);
        }
        e.out.extend(e.low.to_be_bytes());
        let head = [pulses.len() as u32, e.out.len() as u32].map(u32::to_le_bytes).concat();
        chunk(&[b'H', b'T', b'P', half_track], &[head, e.out].concat())
    }

    fn file(chunks: &[Vec<u8>]) -> Vec<u8> {
        let body = chunks.concat();
        let head = [0, 0, body.len() as u32, crc32(&body)].map(u32::to_le_bytes).concat();
        [MAGIC, &head, &body].concat()
    }

    /// A .p64 of these half-tracks.
    pub(crate) fn p64(tracks: &[(u8, Vec<Pulse>)]) -> Vec<u8> {
        let mut chunks: Vec<_> = tracks.iter().map(|(h, p)| track_chunk(*h, p)).collect();
        chunks.push(chunk(b"DONE", &[]));
        file(&chunks)
    }

    fn some_pulses() -> Vec<Pulse> {
        let mut at = 0;
        (0..5000u32)
            .map(|i| {
                at += [52, 104, 156, 611][(i * i % 7 % 4) as usize];
                (at, if i % 9 == 0 { i << 18 } else { u32::MAX })
            })
            .collect()
    }

    #[test]
    fn the_checksum_is_the_usual_crc_32() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn a_p64_has_the_pulses_it_was_made_of() {
        let (a, b) = (some_pulses(), vec![(7, 1), (TURN - 1, u32::MAX)]);
        let image = p64(&[(2, a.clone()), (85, b.clone()), (3, vec![]), (86, b.clone())]);
        let t = read(&image, 84).unwrap();
        assert_eq!(t.len(), 84);
        assert!(t[0] == a && t[83] == b);
        assert!(t[1..83].iter().all(Vec::is_empty));
    }

    #[test]
    fn a_damaged_p64_is_refused() {
        let good = p64(&[(2, some_pulses())]);
        for len in (0..good.len()).step_by(37) {
            assert!(read(&good[..len], 84).is_err(), "{len} bytes of it");
        }
        for at in (0..8).chain(16..good.len()).step_by(41) {
            let mut v = good.clone();
            v[at] ^= 0x10;
            assert!(read(&v, 84).is_err(), "byte {at} changed");
        }
        let mut v = good.clone();
        v[20] ^= 1; // only the checksum of the whole
        assert!(read(&v, 84).unwrap_err().contains("wrong checksum"));
        // right checksums around nonsense
        let bad = |c: Vec<u8>| read(&file(&[c]), 84).unwrap_err();
        assert!(bad(b"DONE\x05\0\0\0\0\0\0\0".to_vec()).contains("cut off"));
        assert!(bad(b"DON".to_vec()).contains("half a chunk"));
        let track = |count: u32, size: u32, data: &[u8]| {
            chunk(b"HTP\x02", &[&count.to_le_bytes()[..], &size.to_le_bytes(), data].concat())
        };
        for c in [track(1, 0, &[]), track(TURN + 1, 4, &[0; 4]), track(5, 9, &[0; 4]), track(1, u32::MAX, &[0; 4])] {
            assert!(bad(c).contains("does not decode"));
        }
        // six full tracks, each a few bytes of file
        let full = track(TURN, 4, &[0xff; 4]);
        assert!(read(&file(&vec![full; 6]), 84).unwrap_err().contains("more pulses"));
    }
}
