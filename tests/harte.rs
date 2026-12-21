//! Tom Harte's 6502 single-step tests: 10,000 random cases for each of the 256 opcodes,
//! recorded with every bus cycle. Needs the converted files: run
//! `python3 -I tools/harte.py` once (it downloads 1 GB and keeps 155 MB outside the repo).
//! Without them the tests say so and pass, unless R65_REQUIRE_HARTE=1.
//!
//! Real-chip mode, per case: PC, SP, A, X, Y; the flags without B (B is not a flag in the
//! chip, only a bit in the pushed copy, and that copy is compared as memory); every listed
//! memory cell; and the whole bus trace: every cycle's address, value and direction, in
//! order. A JAM opcode must stop the CPU (its first two cycles are compared; after that
//! the chip only reads $FFFF/$FFFE), no other opcode may.
//!
//! py65 mode (which has no per-cycle bus) is compared as far as py65 goes: registers,
//! flags, memory, the cycle count, the writes in order, and its reads must be the chip's
//! reads in the same order with the same values, some left out. Its known differences
//! are pinned case by case.
//!
//! The converted files are checked against tools/harte_bin.sha256 before use. If some are
//! there and others missing, the test fails; only a missing set skips it.

mod common;

use r65::{Bus, Mpu};
use std::path::PathBuf;

const COMMIT: &str = "2f6980a2d957";
const TESTS_PER_FILE: usize = 10_000;
const JAMS: [u8; 12] = [0x02, 0x12, 0x22, 0x32, 0x42, 0x52, 0x62, 0x72, 0x92, 0xb2, 0xd2, 0xf2];

const REGS: u16 = 1;
const FLAGS: u16 = 2;
const RAM: u16 = 4;
const CYCLES: u16 = 8;
const WRITES: u16 = 16;
const STRAY: u16 = 32;
const READS: u16 = 64;
const TRACE: u16 = 128;
const JAM: u16 = 256;
/// py65 mode: the read-modify-write's single write is the chip's last write.
const SINGLE_WRITE: u16 = 512;
/// py65 mode: `DEC abs` takes 3 cycles.
const DEC3: u16 = 1024;
const KINDS: [(u16, &str); 11] = [
    (REGS, "registers"),
    (FLAGS, "flags"),
    (RAM, "memory"),
    (CYCLES, "cycles"),
    (WRITES, "writes"),
    (STRAY, "unlisted address"),
    (READS, "reads not the chip's"),
    (TRACE, "bus trace"),
    (JAM, "jam"),
    (SINGLE_WRITE, "py65 single write"),
    (DEC3, "py65 DEC abs 3 cycles"),
];

struct State {
    pc: u16,
    s: u8,
    a: u8,
    x: u8,
    y: u8,
    p: u8,
    ram: Vec<(u16, u8)>,
}

struct Case {
    init: State,
    fin: State,
    cycles: Vec<(u16, u8, bool)>,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u8(&mut self) -> u8 {
        let v = self.0[0];
        self.0 = &self.0[1..];
        v
    }
    fn u16(&mut self) -> u16 {
        self.u8() as u16 | (self.u8() as u16) << 8
    }
    fn state(&mut self) -> State {
        let (pc, s, a, x, y, p) = (self.u16(), self.u8(), self.u8(), self.u8(), self.u8(), self.u8());
        let n = self.u8();
        let ram = (0..n).map(|_| (self.u16(), self.u8())).collect();
        State { pc, s, a, x, y, p, ram }
    }
}

fn parse(data: &[u8], opcode: u8) -> Vec<Case> {
    assert_eq!(&data[..8], b"R65HARTE", "not a converted test file");
    assert_eq!((data[8], data[9]), (1, opcode), "version or opcode");
    let count = u32::from_le_bytes(data[10..14].try_into().unwrap()) as usize;
    assert_eq!(count, TESTS_PER_FILE);
    let mut r = Reader(&data[14..]);
    let cases: Vec<Case> = (0..count)
        .map(|_| {
            let init = r.state();
            let fin = r.state();
            let n = r.u8();
            let cycles = (0..n).map(|_| (r.u16(), r.u8(), r.u8() != 0)).collect();
            Case { init, fin, cycles }
        })
        .collect();
    assert!(r.0.is_empty(), "trailing bytes");
    cases
}

/// 64 KB of RAM that notes every access.
struct TestBus {
    mem: Vec<u8>,
    /// stamp[addr] == id: this case lists the address.
    stamp: Vec<u32>,
    id: u32,
    trace: Vec<(u16, u8, bool)>,
    stray: bool,
}

impl Bus for TestBus {
    fn read(&mut self, addr: u16) -> u8 {
        self.stray |= self.stamp[addr as usize] != self.id;
        let v = self.mem[addr as usize];
        self.trace.push((addr, v, false));
        v
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.stray |= self.stamp[addr as usize] != self.id;
        self.trace.push((addr, value, true));
        self.mem[addr as usize] = value;
    }
}

fn data_dir() -> PathBuf {
    match std::env::var_os("R65_HARTE_DIR") {
        Some(d) => d.into(),
        None => PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(format!("Library/Caches/r65/harte-{COMMIT}")),
    }
}

/// All 256 opcodes' cases (checked against their pinned hashes), or None when none of the
/// files are there (and they are not required).
fn load_all() -> Option<Vec<Vec<Case>>> {
    let pins: std::collections::HashMap<String, String> = include_str!("../tools/harte_bin.sha256")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| {
            let mut w = l.split_whitespace();
            let digest = w.next().unwrap().to_string();
            (w.next().unwrap().to_string(), digest)
        })
        .collect();
    assert_eq!(pins.len(), 256, "tools/harte_bin.sha256 lists all 256 files");
    let dir = data_dir();
    let present = (0..=255u8).filter(|op| dir.join(format!("{op:02x}.bin")).exists()).count();
    if present == 0 && std::env::var_os("R65_REQUIRE_HARTE").is_none() {
        common::skipped(&format!(
            "no files in {}, run python3 -I tools/harte.py (R65_REQUIRE_HARTE=1 makes this fail)",
            dir.display()
        ));
        return None;
    }
    Some(
        (0..=255u8)
            .map(|op| {
                let name = format!("{op:02x}.bin");
                let path = dir.join(&name);
                let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e} (incomplete set)", path.display()));
                assert_eq!(&sha256_hex(&data), &pins[&name], "{}: not the pinned file", path.display());
                parse(&data, op)
            })
            .collect(),
    )
}

/// Is `part` what is left of `all` with some elements taken out (order kept)?
fn is_subsequence<T: PartialEq>(part: &[T], all: &[T]) -> bool {
    let mut it = all.iter();
    part.iter().all(|p| it.any(|a| a == p))
}

/// Runs one case; returns what differs (0 = nothing).
fn run(bus: &mut TestBus, mpu: &mut Mpu, case: &Case, opcode: u8) -> u16 {
    bus.id += 1;
    bus.trace.clear();
    bus.stray = false;
    for &(addr, _) in case.fin.ram.iter() {
        bus.stamp[addr as usize] = bus.id;
    }
    for &(addr, value) in case.init.ram.iter() {
        bus.stamp[addr as usize] = bus.id;
        bus.mem[addr as usize] = value;
    }
    let i = &case.init;
    (mpu.pc, mpu.sp, mpu.a, mpu.x, mpu.y, mpu.p) = (i.pc, i.s, i.a, i.x, i.y, i.p);
    mpu.jammed = false;
    let before = mpu.processor_cycles;
    mpu.step(bus);
    let cycles = mpu.processor_cycles - before;

    let f = &case.fin;
    let jam = JAMS.contains(&opcode);
    let mut diff = 0;
    if (mpu.pc, mpu.sp, mpu.a, mpu.x, mpu.y) != (f.pc, f.s, f.a, f.x, f.y) {
        diff |= REGS;
    }
    if (mpu.p | 0x10) != (f.p | 0x10) {
        diff |= FLAGS;
    }
    if f.ram.iter().any(|&(addr, value)| bus.mem[addr as usize] != value) {
        diff |= RAM;
    }
    if bus.stray {
        diff |= STRAY;
    }
    if mpu.jammed != jam {
        diff |= JAM;
    }
    if mpu.real_chip {
        let n = if jam { 2 } else { case.cycles.len() };
        if bus.trace != case.cycles[..n] || cycles != n as u64 {
            diff |= TRACE;
        }
        return diff;
    }
    if cycles != case.cycles.len() as u64 {
        diff |= if opcode == 0xce && cycles == 3 { DEC3 } else { CYCLES };
    }
    let writes: Vec<_> = bus.trace.iter().filter(|c| c.2).copied().collect();
    let chip_writes: Vec<_> = case.cycles.iter().filter(|c| c.2).copied().collect();
    if writes != chip_writes {
        diff |= if chip_writes.len() == 2 && writes[..] == chip_writes[1..] { SINGLE_WRITE } else { WRITES };
    }
    let reads: Vec<_> = bus.trace.iter().filter(|c| !c.2).copied().collect();
    let chip_reads: Vec<_> = case.cycles.iter().filter(|c| !c.2).copied().collect();
    if !is_subsequence(&reads, &chip_reads) {
        diff |= READS;
    }
    diff
}

/// Runs the opcodes; returns per opcode how many cases differ in each kind and the first
/// few differing case numbers, and prints the first differing case of each opcode.
fn sweep(all: &[Vec<Case>], opcodes: impl Iterator<Item = u8>, real_chip: bool) -> Vec<(u8, [u32; 11], Vec<usize>)> {
    let mut bus = TestBus { mem: vec![0; 0x10000], stamp: vec![0; 0x10000], id: 0, trace: Vec::new(), stray: false };
    let mut mpu = Mpu::with_start_pc(&mut bus, Some(0));
    mpu.real_chip = real_chip;
    let mut out = Vec::new();
    for opcode in opcodes {
        let mut counts = [0u32; 11];
        let mut which = Vec::new();
        for (n, case) in all[opcode as usize].iter().enumerate() {
            let diff = run(&mut bus, &mut mpu, case, opcode);
            for (k, (bit, _)) in KINDS.iter().enumerate() {
                counts[k] += (diff & bit != 0) as u32;
            }
            if diff != 0 && diff & (SINGLE_WRITE | DEC3) != diff {
                if which.is_empty() {
                    let (i, f) = (&case.init, &case.fin);
                    eprintln!(
                        "{opcode:02x} case {n}: pc {:04x} s {:02x} a {:02x} x {:02x} y {:02x} p {:02x} ram {:x?}\n   chip: pc {:04x} s {:02x} a {:02x} x {:02x} y {:02x} p {:02x} ram {:x?}\n         cycles {:x?}\n   r65:  pc {:04x} s {:02x} a {:02x} x {:02x} y {:02x} p {:02x} trace {:x?}",
                        i.pc, i.s, i.a, i.x, i.y, i.p, i.ram, f.pc, f.s, f.a, f.x, f.y, f.p, f.ram, case.cycles,
                        mpu.pc, mpu.sp, mpu.a, mpu.x, mpu.y, mpu.p, bus.trace
                    );
                }
                if which.len() < 10 {
                    which.push(n);
                }
            }
        }
        if counts.iter().any(|&c| c != 0) {
            let what: Vec<String> =
                KINDS.iter().zip(counts).filter(|(_, c)| *c != 0).map(|((_, name), c)| format!("{name} {c}")).collect();
            eprintln!("{opcode:02x}: {}", what.join(", "));
            out.push((opcode, counts, which));
        }
    }
    out
}

#[test]
fn real_chip_mode_matches_the_chip_on_all_256_opcodes_cycle_for_cycle() {
    let Some(all) = load_all() else { return };
    let differing = sweep(&all, 0..=255, true);
    assert!(differing.is_empty(), "{} opcodes differ from the chip (see above)", differing.len());
}

/// py65's own behaviour, measured against the chip: its 151 opcodes agree in registers,
/// flags, memory and reads. The only differences: the 24 read-modify-write opcodes with a
/// memory operand write once (the chip's second, final write), `DEC abs` takes 3 cycles,
/// and one JSR case: it lies in the stack page where its own push lands (case 4044).
#[test]
fn py65_mode_differs_from_the_chip_only_where_documented() {
    let Some(all) = load_all() else { return };
    let documented = (0..=255u8).filter(|&op| r65::tables::CYCLES[op as usize] != 0);
    let rmw = |op: u8| matches!(op & 0x0f, 0x06 | 0x0e) && matches!(op >> 4, 0..=7 | 0xc..=0xf);
    let n = TESTS_PER_FILE as u32;
    let mut seen = 0;
    for (op, counts, which) in sweep(&all, documented, false) {
        let single = if rmw(op) { n } else { 0 };
        let dec = if op == 0xce { n } else { 0 };
        // the JSR case: py65 pushes before it reads the high operand byte, so it reads the
        // byte its own push wrote
        let jsr = (op == 0x20) as u32;
        assert_eq!(counts, [jsr, 0, 0, 0, 0, 0, jsr, 0, 0, single, dec], "opcode {op:02x}");
        if op == 0x20 {
            assert_eq!(which, [4044], "the JSR case");
        }
        seen += 1;
    }
    assert_eq!(seen, 25, "the 24 read-modify-write opcodes and JSR");
}

/// SHA-256 (FIPS 180-4), for checking the converted files without a dependency.
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98,
        0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786,
        0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8,
        0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819,
        0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a,
        0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] =
        [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 64];
        for t in 0..16 {
            w[t] = u32::from_be_bytes(block[4 * t..4 * t + 4].try_into().unwrap());
        }
        for t in 16..64 {
            let s0 = w[t - 15].rotate_right(7) ^ w[t - 15].rotate_right(18) ^ (w[t - 15] >> 3);
            let s1 = w[t - 2].rotate_right(17) ^ w[t - 2].rotate_right(19) ^ (w[t - 2] >> 10);
            w[t] = w[t - 16].wrapping_add(s0).wrapping_add(w[t - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for t in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[t]).wrapping_add(w[t]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

#[test]
fn sha256_is_right() {
    assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(sha256_hex(&[b'a'; 1000]), "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3");
}
