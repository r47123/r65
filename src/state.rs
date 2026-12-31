//! A machine as data: [`C64::save_state`](crate::c64::C64::save_state),
//! [`load_state`](crate::c64::C64::load_state), [`state_hash`](crate::c64::C64::state_hash)
//! and [`state_diff`](crate::c64::C64::state_diff).
//!
//! Every part of the machine says once, in one place, which fields it has (`walk_fields!`);
//! saving, loading and comparing all go through that list, so they cannot disagree. The
//! list takes the struct apart completely: a field added later and forgotten here does not
//! compile.

use crate::c64::{Roms, C64};
use crate::drive1541::Drive1541;
use std::collections::{HashMap, VecDeque};
use std::fmt;

/// What a saved state can be large: a 16 MB RAM expansion, a cartridge, and room for 200
/// disks beside the drive.
pub const MAX_BYTES: u64 = 256_000_000;

/// Goes through a machine's fields in order: copies them out, puts saved ones in, or notes
/// where each one lies in the saved bytes.
pub(crate) struct Walker<'a> {
    pub out: Vec<u8>,
    input: Option<&'a [u8]>,
    path: String,
    leaves: Option<Vec<Leaf>>,
    /// Leave out the counters only tools look at (for the hash and the comparison).
    machine_only: bool,
    pub error: Option<String>,
}

/// A field's place in the saved bytes.
struct Leaf {
    path: String,
    from: usize,
    to: usize,
    /// An array of bytes (compared byte by byte), not one number.
    array: bool,
}

impl<'a> Walker<'a> {
    pub fn save() -> Self {
        Walker { out: Vec::with_capacity(0x40000), input: None, path: String::new(), leaves: None, machine_only: false, error: None }
    }

    pub fn list() -> Self {
        Walker { leaves: Some(Vec::new()), machine_only: true, ..Self::save() }
    }

    pub fn hashed() -> Self {
        Walker { machine_only: true, ..Self::save() }
    }

    pub fn tools(&self) -> bool {
        !self.machine_only
    }

    pub fn load(bytes: &'a [u8]) -> Self {
        Walker { out: Vec::new(), input: Some(bytes), path: String::new(), leaves: None, machine_only: false, error: None }
    }

    pub fn loading(&self) -> bool {
        self.input.is_some()
    }

    /// Bytes a load has not read yet.
    pub fn left(&self) -> usize {
        self.input.map_or(0, <[u8]>::len)
    }

    pub fn fail(&mut self, why: &str) {
        if self.error.is_none() {
            self.error = Some(format!("{}: {why}", self.path));
        }
    }

    fn raw(&mut self, b: &mut [u8], array: bool) {
        match &mut self.input {
            Some(i) => match i.split_at_checked(b.len()) {
                Some((now, rest)) => {
                    b.copy_from_slice(now);
                    *i = rest;
                }
                None => self.fail("the state ends too early"),
            },
            None => {
                let from = self.out.len();
                self.out.extend_from_slice(b);
                if let Some(l) = &mut self.leaves {
                    l.push(Leaf { path: self.path.clone(), from, to: self.out.len(), array });
                }
            }
        }
    }

    pub fn field(&mut self, name: &str, f: &mut (impl Walk + ?Sized)) {
        if self.leaves.is_none() && self.error.is_none() && !self.loading() {
            return f.walk(self);
        }
        let n = self.path.len();
        if n > 0 && !name.starts_with('[') {
            self.path.push('.');
        }
        self.path.push_str(name);
        f.walk(self);
        self.path.truncate(n);
    }

    fn item(&mut self, i: usize, f: &mut (impl Walk + ?Sized)) {
        if self.leaves.is_some() { self.field(&format!("[{i}]"), f) } else { f.walk(self) }
    }

    /// The length of a list: saved, or read (then at most what the bytes left can hold).
    fn len(&mut self, n: usize) -> usize {
        let mut n = n as u64;
        n.walk(self);
        if self.loading() && n > self.left() as u64 {
            self.fail("a list longer than the state");
            return 0;
        }
        n as usize
    }
}

/// Something a machine consists of.
pub(crate) trait Walk {
    fn walk(&mut self, w: &mut Walker);
    fn walk_slice(s: &mut [Self], w: &mut Walker)
    where
        Self: Sized,
    {
        for (i, x) in s.iter_mut().enumerate() {
            w.item(i, x);
        }
    }
}

/// `Walk` for a struct: all its fields, by name; `skip` those that are not the machine's
/// state (ROMs, tools' lists, pictures), `tools` those that are only counted for tools
/// (saved, but no part of the hash).
macro_rules! walk_fields {
    ($t:ty { $($f:ident),* $(,)? } $(skip { $($s:ident),* $(,)? })? $(tools { $($k:ident),* $(,)? })?) => {
        impl $crate::state::Walk for $t {
            fn walk(&mut self, w: &mut $crate::state::Walker) {
                let Self { $($f,)* $($($s: _,)*)? $($($k,)*)? } = self;
                $(w.field(stringify!($f), $f);)*
                $(if w.tools() { $(w.field(stringify!($k), $k);)* })?
            }
        }
    };
}

/// `Walk` for an enum without data: its place in the list.
macro_rules! walk_enum {
    ($t:ident { $($v:ident),* $(,)? }) => {
        impl $crate::state::Walk for $t {
            fn walk(&mut self, w: &mut $crate::state::Walker) {
                const ALL: &[$t] = &[$($t::$v),*];
                match self { $($t::$v => {})* } // a variant missing above does not compile
                let mut n = ALL.iter().position(|v| v == self).unwrap() as u8;
                n.walk(w);
                match ALL.get(n as usize) {
                    Some(v) => *self = *v,
                    None => w.fail("no such value"),
                }
            }
        }
    };
}
pub(crate) use {walk_enum, walk_fields};

impl Walk for u8 {
    fn walk(&mut self, w: &mut Walker) {
        w.raw(std::slice::from_mut(self), false);
    }
    fn walk_slice(s: &mut [u8], w: &mut Walker) {
        w.raw(s, true);
    }
}

macro_rules! numbers {
    ($($t:ty)*) => { $(impl Walk for $t {
        fn walk(&mut self, w: &mut Walker) {
            let mut b = self.to_le_bytes();
            w.raw(&mut b, false);
            *self = <$t>::from_le_bytes(b);
        }
    })* };
}
numbers!(u16 u32 u64 u128 i16 i32 i64 f32);

impl Walk for usize {
    fn walk(&mut self, w: &mut Walker) {
        let mut n = *self as u64;
        n.walk(w);
        *self = n as usize;
    }
}

impl Walk for bool {
    fn walk(&mut self, w: &mut Walker) {
        let mut n = *self as u8;
        n.walk(w);
        *self = n != 0;
    }
}

impl<T: Walk, const N: usize> Walk for [T; N] {
    fn walk(&mut self, w: &mut Walker) {
        T::walk_slice(self, w);
    }
}

impl<T: Walk> Walk for Box<T> {
    fn walk(&mut self, w: &mut Walker) {
        (**self).walk(w);
    }
}

impl<T: Walk + Default + Clone> Walk for Vec<T> {
    fn walk(&mut self, w: &mut Walker) {
        let n = w.len(self.len());
        if !w.loading() {
            return T::walk_slice(self, w);
        }
        // little by little: an element can be larger than its bytes, and a wrong length ends
        // where the bytes do
        self.truncate(n);
        T::walk_slice(self, w);
        while self.len() < n && w.error.is_none() {
            let from = self.len();
            self.resize(n.min(from + 0x10000 / size_of::<T>().max(1) + 1), T::default());
            T::walk_slice(&mut self[from..], w);
        }
    }
}

impl<T: Walk> Walk for [T] {
    fn walk(&mut self, w: &mut Walker) {
        T::walk_slice(self, w);
    }
}

impl Walk for String {
    fn walk(&mut self, w: &mut Walker) {
        let mut b = std::mem::take(self).into_bytes();
        b.walk(w);
        *self = String::from_utf8(b).unwrap_or_else(|_| {
            w.fail("a name that is no text");
            String::new()
        });
    }
}

impl Walk for VecDeque<u8> {
    fn walk(&mut self, w: &mut Walker) {
        let mut v: Vec<u8> = self.iter().copied().collect();
        v.walk(w);
        if w.loading() {
            *self = v.into();
        }
    }
}

impl<T: Walk + Default> Walk for Option<T> {
    fn walk(&mut self, w: &mut Walker) {
        let mut some = self.is_some();
        w.field("set", &mut some);
        if w.loading() {
            *self = some.then(T::default);
        }
        if let Some(x) = self {
            x.walk(w);
        }
    }
}

impl<A: Walk, B: Walk> Walk for (A, B) {
    fn walk(&mut self, w: &mut Walker) {
        w.item(0, &mut self.0);
        w.item(1, &mut self.1);
    }
}

impl<A: Walk, B: Walk, C: Walk> Walk for (A, B, C) {
    fn walk(&mut self, w: &mut Walker) {
        w.item(0, &mut self.0);
        w.item(1, &mut self.1);
        w.item(2, &mut self.2);
    }
}

/// 128 bits over `data`: fast, the same on every machine, not cryptographic.
pub(crate) fn hash(data: &[u8]) -> u128 {
    fn mix(a: u64, b: u64) -> u64 {
        let m = a as u128 * b as u128;
        m as u64 ^ (m >> 64) as u64
    }
    const K: [u64; 4] = [0x9e37_79b9_7f4a_7c15, 0xe703_7ed1_a0b4_28db, 0x8ebc_6af0_9c88_c6e3, 0x5899_65cc_7537_4cc3];
    let (mut a, mut b) = (data.len() as u64 ^ K[0], K[1]);
    let mut eat = |c: &[u8; 16]| {
        let x = u64::from_le_bytes(c[..8].try_into().unwrap());
        let y = u64::from_le_bytes(c[8..].try_into().unwrap());
        // adding the old value keeps it if a product should come out as 0
        a = mix(a ^ x ^ K[2], y ^ K[0]).wrapping_add(a.rotate_left(23));
        b = mix(b ^ y ^ K[3], x ^ K[1]).wrapping_add(b.rotate_left(29));
    };
    let (blocks, rest) = data.as_chunks::<16>();
    blocks.iter().for_each(&mut eat);
    let mut last = [0; 16];
    last[..rest.len()].copy_from_slice(rest);
    eat(&last);
    let (h, l) = (mix(a ^ K[1], b ^ K[2]), mix(a ^ K[3], b.rotate_left(32) ^ K[0]));
    (h as u128) << 64 | l as u128
}

/// One difference between two machines ([`C64::state_diff`](crate::c64::C64::state_diff)).
/// Printed: `ram $0400: 20 -> 01`, `cia1.ta: 17 -> 9`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    /// The field: `cpu.a`, `ram`, `color`, `vic`, `sid.regs`, `cia1.ta`, `drive.bus.ram` …
    /// (r65's own names; only the ones listed here are meant to stay).
    pub name: String,
    /// In an array of bytes: the first differing one. For `ram`, `color`, `vic` and
    /// `sid.regs` that is counted from $0000, $D800, $D000 and $D400.
    pub at: Option<usize>,
    /// The bytes here and in the other machine: in an array those from `at` on that differ
    /// in a row, else the number, low byte first.
    pub here: Vec<u8>,
    pub there: Vec<u8>,
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Some(at) = self.at else {
            let n = |b: &[u8]| b.iter().rev().fold(0u128, |n, &b| n << 8 | b as u128);
            return write!(f, "{}: {} -> {}", self.name, n(&self.here), n(&self.there));
        };
        let base = match self.name.as_str() {
            "color" => 0xd800,
            "vic" => 0xd000,
            "sid.regs" => 0xd400,
            _ => 0,
        };
        write!(f, "{} ${:04x}:", self.name, base + at)?;
        let hex = |f: &mut fmt::Formatter<'_>, b: &[u8]| {
            b.iter().take(16).try_for_each(|b| write!(f, " {b:02x}"))?;
            if b.len() > 16 { write!(f, " … ({} bytes)", b.len()) } else { Ok(()) }
        };
        hex(f, &self.here)?;
        write!(f, " ->")?;
        hex(f, &self.there)
    }
}

/// What differs between two listed walks. A field only one of them has (behind an `Option`
/// or in a longer list) shows as the difference of that option or length.
pub(crate) fn diff(a: Walker, b: Walker) -> Vec<Difference> {
    let (la, lb) = (a.leaves.unwrap_or_default(), b.leaves.unwrap_or_default());
    let by_path: HashMap<(&str, bool), &Leaf> = lb.iter().map(|l| ((l.path.as_str(), l.array), l)).collect();
    let mut out = Vec::new();
    for l in &la {
        let Some(m) = by_path.get(&(l.path.as_str(), l.array)) else { continue };
        let (x, y) = (&a.out[l.from..l.to], &b.out[m.from..m.to]);
        if x == y {
            continue;
        }
        let mut push = |at, x: &[u8], y: &[u8]| {
            out.push(Difference { name: l.path.clone(), at, here: x.to_vec(), there: y.to_vec() })
        };
        if !l.array {
            push(None, x, y);
            continue;
        }
        let n = x.len().min(y.len()); // a different length has its own entry
        let mut i = 0;
        while i < n {
            let from = i;
            while i < n && x[i] != y[i] {
                i += 1;
            }
            if i > from {
                push(Some(from), &x[from..i], &y[from..i]);
            }
            i += 1;
        }
    }
    out
}

const MAGIC: &[u8; 8] = b"r65state";
/// Goes up when the saved fields change (the test `the_format_has_its_number` notices).
const FORMAT: u32 = 6;

impl C64 {
    /// All fields but the drive's ROM (a loaded drive needs one to begin with).
    fn walk_state(&mut self, w: &mut Walker, drive_rom: Option<&[u8]>) {
        let Self { cpu, bus, watch: _, hits: _, undocumented, instructions, entry_at } = self;
        w.field("cpu", cpu);
        bus.walk(w);
        let mut drive = bus.drive.is_some();
        w.field("drive", &mut drive);
        if w.loading() {
            bus.drive = None;
            if drive {
                match Drive1541::new(drive_rom.unwrap_or(&[]), 0) {
                    Ok(d) => bus.drive = Some(Box::new(d)),
                    Err(e) => w.fail(&e),
                }
            }
        }
        if let Some(d) = &mut bus.drive {
            w.field("drive", d);
        }
        if w.tools() {
            w.field("undocumented", undocumented);
            w.field("instructions", instructions);
            w.field("entry_at", entry_at);
        }
    }

    fn rom_hash(&self) -> u128 {
        hash(&self.bus.rom_bytes().concat())
    }

    /// The whole machine as bytes: CPU, RAM, the chips to the cycle, the drive with its
    /// disk. [`load_state`](Self::load_state) makes a machine of them that runs on exactly
    /// as this one does, from any point (the middle of a frame, a drive in the middle of a
    /// LOAD).
    ///
    /// Not in it: the ROMs (only a checksum), what tools collect (`watch`, `hits`, the
    /// write and SID logs, an input script's waits). Of a sound recording (`Sid::start_audio`)
    /// the state of filter and resampler is in it, not the samples so far: the loaded
    /// machine's recording begins empty, and its samples are the ones that follow here. The
    /// bytes are for the r65 that wrote them: another version may refuse them.
    ///
    /// (`&mut` because one list of fields serves saving and loading; nothing changes.)
    pub fn save_state(&mut self) -> Vec<u8> {
        let mut w = Walker::save();
        w.out.extend_from_slice(MAGIC);
        w.out.extend_from_slice(&FORMAT.to_le_bytes());
        self.rom_hashes().iter().for_each(|r| w.out.extend_from_slice(&r.to_le_bytes()));
        self.settle(); // a recording has all its samples up to now
        self.walk_state(&mut w, None);
        let sum = hash(&w.out);
        w.out.extend_from_slice(&sum.to_le_bytes());
        w.out
    }

    /// The machine [`save_state`](Self::save_state) wrote, with the same ROMs. If it has a
    /// drive, its ROM is the one [`drive1541::find_rom`](crate::drive1541::find_rom) finds;
    /// [`load_state_with`](Self::load_state_with) takes it as an argument.
    ///
    /// Damaged bytes are refused (a checksum), but this is no format for files from
    /// strangers: one made up on purpose can make r65 panic later.
    /// [`C64Bus::picture`](crate::c64::C64Bus::picture) is blank until the next `draw` or
    /// `save_png`.
    pub fn load_state(bytes: &[u8], roms: Roms) -> Result<C64, String> {
        Self::load(bytes, roms, None)
    }

    /// `load_state` with the drive's ROM.
    pub fn load_state_with(bytes: &[u8], roms: Roms, drive_rom: &[u8]) -> Result<C64, String> {
        Self::load(bytes, roms, Some(drive_rom))
    }

    fn load(bytes: &[u8], roms: Roms, drive_rom: Option<&[u8]>) -> Result<C64, String> {
        const HEAD: usize = 8 + 4 + 16 + 16;
        if bytes.len() < HEAD + 16 || &bytes[..8] != MAGIC {
            return Err("not a state r65 saved".into());
        }
        let format = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        if format != FORMAT {
            return Err(format!("a state of another r65 (format {format}, this one reads {FORMAT})"));
        }
        let number = |at: usize| u128::from_le_bytes(bytes[at..at + 16].try_into().unwrap());
        let end = bytes.len() - 16;
        if hash(&bytes[..end]) != number(end) {
            return Err("the state is damaged (its checksum does not fit)".into());
        }
        let mut m = C64::new(roms);
        if m.rom_hash() != number(12) {
            return Err("the state was saved with other C64 ROMs".into());
        }
        let found;
        let drive_rom = match (number(28), drive_rom) {
            (0, _) => None,
            (sum, rom) => {
                let rom = match rom {
                    Some(r) => r,
                    None => {
                        found = crate::drive1541::find_rom().map_err(|e| e.to_string())?;
                        &found
                    }
                };
                if hash(rom) != sum {
                    return Err("the state was saved with another 1541 ROM".into());
                }
                Some(rom)
            }
        };
        let mut w = Walker::load(&bytes[HEAD..end]);
        m.walk_state(&mut w, drive_rom);
        match w.error {
            Some(e) => Err(format!("the state does not fit: {e}")),
            None if w.left() > 0 => Err(format!("the state does not fit: {} bytes too many", w.left())),
            None => Ok(m),
        }
    }

    /// Bring what is worked out late (the CIAs, the SID) up to now, so that two equal
    /// machines are equal in every field.
    fn settle(&mut self) {
        self.bus.sync_cias();
        self.bus.sid.sync(self.bus.clock);
    }

    /// A number for the whole state: two machines with the same one will run on the same.
    /// The clock, the frame and the disk are in it, so the same place of a game at another
    /// time has another; not in it are the counters only tools read (`instructions`,
    /// `undocumented`, `stolen`, `sid_writes`, which voices were heard) and the sound recorder,
    /// though a saved state has its filter. For telling states
    /// apart, not for security; stable within one r65 version.
    pub fn state_hash(&mut self) -> u128 {
        self.settle();
        let mut w = Walker::hashed();
        self.walk_state(&mut w, None);
        let roms = self.rom_hashes();
        w.out.extend(roms.iter().flat_map(|r| r.to_le_bytes()));
        hash(&w.out)
    }

    /// The checksums of the C64's ROMs and the drive's (0: no drive).
    fn rom_hashes(&self) -> [u128; 2] {
        [self.rom_hash(), self.bus.drive.as_ref().map_or(0, |d| hash(d.rom()))]
    }

    /// Where this machine and another differ, field by field, neighbouring bytes of an
    /// array in one entry; empty if [`state_hash`](Self::state_hash) is the same.
    pub fn state_diff(&mut self, other: &mut C64) -> Vec<Difference> {
        let list = |m: &mut C64| {
            m.settle();
            let mut w = Walker::list();
            m.walk_state(&mut w, None);
            w
        };
        let mut v = diff(list(self), list(other));
        // (of ROMs only that they differ: 8 bytes of their checksums)
        for (name, (x, y)) in ["roms", "drive.rom"].iter().zip(self.rom_hashes().iter().zip(other.rom_hashes())) {
            if *x != y && (*x != 0 && y != 0) {
                let part = |v: u128| v.to_le_bytes()[..8].to_vec();
                v.push(Difference { name: name.to_string(), at: None, here: part(*x), there: part(y) });
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// If this fails, a field was added, removed, renamed or moved: raise FORMAT and put
    /// the new number here. (A field forgotten in its list does not compile.)
    #[test]
    fn the_format_has_its_number() {
        let Ok(roms) = Roms::find() else { return };
        let mut m = C64::new(roms);
        m.bus.drive = Some(Box::new(Drive1541::new(&[0; 0x4000], 0).unwrap()));
        let mut w = Walker { machine_only: false, ..Walker::list() };
        m.walk_state(&mut w, None);
        let fields: String = w.leaves.unwrap().iter().map(|l| format!("{} {}\n", l.path, l.to - l.from)).collect();
        assert_eq!((FORMAT, format!("{:x}", hash(fields.as_bytes()))), (6, "cf3126c5d5e1bc4ed89b40ce8ed580ef".to_string()));
    }

    /// A list whose length is made up takes no more memory than its bytes say.
    #[test]
    fn a_list_grows_with_its_bytes() {
        let mut bytes = 200_000u64.to_le_bytes().to_vec();
        bytes.resize(200_008, 1);
        let mut w = Walker { input: Some(&bytes), ..Walker::list() };
        let mut v: Vec<Big> = vec![];
        v.walk(&mut w);
        assert!(w.error.is_some() && v.capacity() < 100, "{}", v.capacity());
        let mut w = Walker { input: Some(&bytes), ..Walker::list() };
        let mut v = vec![7u8; 5];
        v.walk(&mut w);
        assert!(w.error.is_none() && v.len() == 200_000 && v.iter().all(|&b| b == 1));
    }

    #[derive(Clone)]
    struct Big([u8; 100_000]);

    impl Default for Big {
        fn default() -> Self {
            Big([0; 100_000])
        }
    }

    impl Walk for Big {
        fn walk(&mut self, w: &mut Walker) {
            self.0.walk(w);
        }
    }

    #[test]
    fn the_hash_sees_every_bit_and_the_length() {
        let mut data = vec![0u8; 100];
        let mut seen = std::collections::HashSet::new();
        assert!(seen.insert(hash(&data)));
        for i in 0..800 {
            data[i / 8] ^= 1 << (i % 8);
            assert!(seen.insert(hash(&data)), "bit {i}");
            data[i / 8] ^= 1 << (i % 8);
        }
        for n in 0..100 {
            assert!(seen.insert(hash(&data[..n])), "length {n}");
        }
    }
}
