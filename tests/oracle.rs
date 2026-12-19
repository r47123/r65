//! r65 against real py65 (fixtures made by tools/py65_oracle.py from the vendored py65):
//! single steps, ADC/SBC exhaustively, and event sequences. Registers, PC, cycles,
//! excycles, addcycles and every memory access in order must be identical.

use std::collections::HashMap;
use std::fmt::Write as _;

use r65::{tables, Bus, Mpu};

fn h32(seed: u32, addr: u32) -> u32 {
    let mut h = addr.wrapping_mul(0x9E37_79B1) ^ seed.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h
}

struct HashMem {
    seed: u32,
    over: HashMap<u16, u8>,
    log: String,
}

impl HashMem {
    fn new(seed: u32) -> Self {
        HashMem { seed, over: HashMap::new(), log: String::new() }
    }
}

impl Bus for HashMem {
    fn read(&mut self, addr: u16) -> u8 {
        let v = match self.over.get(&addr) {
            Some(&v) => v,
            None => h32(self.seed, addr as u32) as u8,
        };
        write!(self.log, " r:{addr:04x}={v:02x}").unwrap();
        v
    }
    fn write(&mut self, addr: u16, value: u8) {
        self.over.insert(addr, value);
        write!(self.log, " w:{addr:04x}={value:02x}").unwrap();
    }
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap_or_else(|_| panic!("bad hex {s:?}"))
}

fn state(m: &Mpu) -> String {
    format!(
        "{:02x} {:02x} {:02x} {:02x} {:02x} {:04x} {} {} {}",
        m.a, m.x, m.y, m.sp, m.p, m.pc, m.processor_cycles, m.excycles, m.addcycles
    )
}

/// "key=value" from a fixture header line.
fn header_count(header: &str, key: &str) -> usize {
    header
        .split_whitespace()
        .find_map(|w| w.trim_end_matches(',').strip_prefix(&format!("{key}=")).map(|v| v.parse().unwrap()))
        .unwrap_or_else(|| panic!("header has no {key}=: {header}"))
}

#[test]
fn single_steps_match_py65() {
    let data = include_str!("data/py65_steps.txt");
    let mut lines = data.lines();
    let header = lines.next().unwrap();
    assert!(header.starts_with("# r65 oracle fixture: steps, py65 f857233"), "{header}");
    let (random, per_op, boundary) =
        (header_count(header, "random"), header_count(header, "per_opcode"), header_count(header, "boundary"));
    assert_eq!((random, per_op, boundary), (16384, 64, 6144), "fixture is not the expected size");

    let mut failures = Vec::new();
    let mut seen = [0usize; 256];
    let mut n = 0;
    for line in lines {
        let mut parts = line.splitn(3, " | ");
        let before: Vec<&str> = parts.next().unwrap().split(' ').collect();
        let after = parts.next().unwrap();
        let accesses = parts.next().unwrap_or("");

        let mut mem = HashMem::new(hex(before[0]));
        let pc = hex(before[6]) as u16;
        let mut mpu = Mpu::with_start_pc(&mut mem, Some(pc));
        mpu.a = hex(before[1]) as u8;
        mpu.x = hex(before[2]) as u8;
        mpu.y = hex(before[3]) as u8;
        mpu.sp = hex(before[4]) as u8;
        mpu.p = hex(before[5]) as u8;
        for preset in before[7].split(',') {
            let (addr, val) = preset.split_once('=').unwrap();
            mem.over.insert(hex(addr) as u16, hex(val) as u8);
        }
        let opcode = mem.over[&pc];
        mem.log.clear();

        let fetched = mpu.step(&mut mem);
        assert_eq!(fetched, opcode);

        let got = state(&mpu);
        let got_acc = mem.log.trim_start();
        seen[opcode as usize] += 1;
        n += 1;
        if got != after || got_acc != accesses {
            failures.push(format!(
                "{} {} ${opcode:02x} (line {})\n  py65: {after} | {accesses}\n  r65:  {got} | {got_acc}",
                tables::MNEMONIC[opcode as usize],
                tables::MODE[opcode as usize],
                n + 1
            ));
        }
    }
    assert_eq!(n, random + boundary, "fixture truncated");
    assert!(seen.iter().all(|&c| c == per_op + boundary / 256), "cases per opcode: {seen:?}");
    if !failures.is_empty() {
        panic!("{} of {n} steps differ from py65:\n{}", failures.len(), failures[..failures.len().min(15)].join("\n"));
    }
}

#[test]
fn adc_sbc_exhaustive_match_py65() {
    let data = include_bytes!("data/py65_adcsbc.bin");
    assert_eq!(data.len(), 2 * 2 * 2 * 2 * 256 * 256, "fixture is not the expected size");
    let mut mem = Box::new([0u8; 0x10000]);
    let mut mpu = Mpu::with_start_pc(&mut *mem, Some(0x1000));
    let mut i = 0;
    let mut failures = Vec::new();
    for op in [0x69u8, 0xe9] {
        mem[0x1000] = op;
        for d in 0..2u8 {
            for c in 0..2u8 {
                for a in 0..=255u8 {
                    for v in 0..=255u8 {
                        mem[0x1001] = v;
                        mpu.pc = 0x1000;
                        mpu.a = a;
                        let p = 0x30 | (d << 3) | c | if (a ^ v) & 1 != 0 { 0xc2 } else { 0 };
                        mpu.p = p;
                        mpu.step(&mut *mem);
                        let (wa, wp) = (data[2 * i], data[2 * i + 1]);
                        if (mpu.a, mpu.p) != (wa, wp) && failures.len() < 15 {
                            failures.push(format!(
                                "{} A={a:02x} M={v:02x} P={p:02x}: py65 A={wa:02x} P={wp:02x}, r65 A={:02x} P={:02x}",
                                if op == 0x69 { "ADC" } else { "SBC" },
                                mpu.a,
                                mpu.p
                            ));
                        }
                        i += 1;
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "ADC/SBC differ from py65:\n{}", failures.join("\n"));
}

#[test]
fn event_sequences_match_py65() {
    let data = include_str!("data/py65_sequences.txt");
    let mut lines = data.lines();
    let header = lines.next().unwrap();
    assert!(header.starts_with("# r65 oracle fixture: sequences, py65 f857233"), "{header}");
    let mut failures = Vec::new();
    let (mut seqs, mut events) = (0, 0);
    let mut cur: Option<(HashMem, Option<Mpu>)> = None;
    let mut start: Option<u16> = None;
    for (no, line) in lines.enumerate() {
        if let Some(rest) = line.strip_prefix("S ") {
            let (seed, s) = rest.split_once(' ').unwrap();
            start = if s == "-" { None } else { Some(hex(s) as u16) };
            cur = Some((HashMem::new(hex(seed)), None));
            seqs += 1;
            continue;
        }
        let mut parts = line.splitn(3, " | ");
        let event_full = parts.next().unwrap();
        let want = parts.next().unwrap();
        let want_acc = parts.next().unwrap_or("").trim();
        let (mem, mpu) = cur.as_mut().expect("event before S line");
        mem.log.clear();
        let mut words = event_full.split(' ');
        let event = words.next().unwrap();
        match event {
            "regs" => {
                let m = mpu.as_mut().unwrap();
                let v: Vec<u8> = words.map(|w| hex(w) as u8).collect();
                (m.a, m.x, m.y, m.sp, m.p) = (v[0], v[1], v[2], v[3], v[4]);
            }
            "C" => *mpu = Some(Mpu::with_start_pc(mem, start)),
            "step" => {
                mpu.as_mut().unwrap().step(mem);
            }
            "irq" => mpu.as_mut().unwrap().irq(mem),
            "nmi" => mpu.as_mut().unwrap().nmi(mem),
            "reset" => mpu.as_mut().unwrap().reset(mem),
            other => panic!("unknown event {other}"),
        }
        events += 1;
        let got = state(mpu.as_ref().unwrap());
        let got_acc = mem.log.trim();
        if (got.as_str(), got_acc) != (want, want_acc) && failures.len() < 15 {
            failures.push(format!("line {}: {event}\n  py65: {want} | {want_acc}\n  r65:  {got} | {got_acc}", no + 2));
        }
    }
    assert_eq!((seqs, events), (400, 400 * 25), "fixture truncated");
    eprintln!("{seqs} sequences, {events} events identical to py65");
    assert!(failures.is_empty(), "sequences differ from py65:\n{}", failures.join("\n"));
}
