//! Ask a run backwards: which instruction wrote this byte, where did the value come from,
//! what is this pixel made of, what ran before this.
//!
//! A run of the emulator is the same every time, so nothing has to be kept but the machine
//! as it was every few frames, and which addresses each stretch wrote and visited
//! ([`Recording`]). An answer runs the one stretch again that holds it, with every write
//! and instruction noted. The program itself runs as always.
//!
//! ```no_run
//! use r65::back::{Place, Recording, Session};
//! use r65::c64::{Roms, C64};
//! let mut m = C64::new(Roms::find()?);
//! let loaded = m.autostart_like_vice(&std::fs::read("game.prg")?)?;
//! let mut rec = Recording::new(m, Default::default(), &[], loaded);
//! rec.run_until(20_000_000);
//! let w = rec.last_write(Place::ram(0x0400), rec.end())?;          // who wrote it last?
//! let mut s = Session::new(rec, Default::default());               // or as `c64back` asks
//! for line in s.command("pixel 100,50")? {
//!     println!("{}", line.text);
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The real chip's core only (`Mpu::real_chip`), not py65's.

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::OnceLock;

use crate::addressing::AddressParser;
use crate::c64::{Bank, Fetch, Fetched, FetchedFrom, Space, Video, Write, C64};
use crate::disassembler::{Disassembler, NMOS6502};
use crate::input::{Action, Script};
use crate::profile::Labels;

/// Where a byte is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The 64 KB of RAM, also under the ROMs and the chips.
    Ram,
    /// A chip's register, colour RAM, or the port at $00/$01.
    Chip,
    /// A ROM or a cartridge: nobody writes it.
    Rom,
}

/// A byte of the machine: an address, and what is meant there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub addr: u16,
    pub kind: Kind,
}

impl Place {
    pub fn ram(addr: u16) -> Place {
        Place { addr, kind: Kind::Ram }
    }

    /// A chip's register; its mirrors count as the same (those of a RAM expansion's:
    /// [`Recording::chip`]).
    pub fn chip(addr: u16) -> Place {
        let addr = match addr {
            0xd000..=0xd3ff => 0xd000 | addr & 0x3f,
            0xd400..=0xd7ff => 0xd400 | addr & 0x1f,
            0xdc00..=0xddff => addr & 0xff0f,
            _ => addr,
        };
        Place { addr, kind: Kind::Chip }
    }

    /// The same on a machine with a RAM expansion (`C64Bus::reu_mirrors`), or without one.
    fn chip_on(reu: bool, addr: u16) -> Place {
        Place::chip(if reu && addr >= 0xdf00 { addr & 0xff1f } else { addr })
    }

    fn of(w: &Write, reu: bool) -> Place {
        if w.io { Place::chip_on(reu, w.addr) } else { Place::ram(w.addr) }
    }

    fn color_ram(self) -> bool {
        self.kind == Kind::Chip && (0xd800..0xdc00).contains(&self.addr)
    }

    /// What the CPU reads and writes in the zero page: the port at $00 and $01.
    fn zero_page(a: u8) -> Place {
        if a < 2 { Place::chip(a as u16) } else { Place::ram(a as u16) }
    }

    /// The bits of it that hold what was written: colours have four.
    fn mask(self) -> u8 {
        if self.color_ram() || self.kind == Kind::Chip && (0xd020..0xd02f).contains(&self.addr) { 15 } else { 0xff }
    }

    /// Those that a read gives back as they were written.
    fn read_back(self) -> u8 {
        match self.addr {
            _ if self.kind != Kind::Chip => 0xff,
            0xd016 => 0x3f,
            0xd018 => 0xfe,
            0xd01a => 0x0f,
            _ => self.mask(),
        }
    }

    /// What a read gives where that is not what was written there last.
    fn input(self) -> Option<&'static str> {
        if self.kind != Kind::Chip {
            return None;
        }
        Some(match self.addr {
            0xd011 | 0xd012 => "the raster line",
            0xd013 | 0xd014 => "the light pen",
            0xd019 => "the VIC's interrupts",
            0xd01e | 0xd01f => "the sprite collisions",
            0xd419 | 0xd41a => "the paddles",
            0xd41b => "voice 3's waveform",
            0xd41c => "voice 3's envelope",
            0xd400..=0xd41f => "the byte last on the SID's bus",
            0xd02f..=0xd03f => "no register",
            0xdc00 => "joystick 2 (and the keyboard)",
            0xdc01 => "the keyboard and joystick 1",
            0xdd00 => "the serial bus (and the VIC's bank)",
            0xdd01 => "the user port",
            0xdc04..=0xdc07 | 0xdd04..=0xdd07 => "a CIA timer",
            0xdc08..=0xdc0b | 0xdd08..=0xdd0b => "a CIA's time of day",
            0xdc0d | 0xdd0d => "a CIA's interrupts",
            0xde00..=0xdfff => "the expansion port",
            _ => return None,
        })
    }
}

/// A register of the CPU (the carry on its own; the other flags carry no values).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reg {
    A = 1,
    X = 2,
    Y = 4,
    Carry = 8,
}

/// Something that has a value and got it from somewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    Byte(Place),
    Reg(Reg),
}

/// One instruction that ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ins {
    /// When it began, and the registers then.
    pub clock: u64,
    pub pc: u16,
    pub bytes: [u8; 3],
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub p: u8,
    /// Its code lay in ROM.
    pub rom: bool,
    /// The address it worked on (for an immediate operand: where that is), and the byte
    /// that was there. A chip's as a tool sees it, for a load what the CPU got.
    pub ea: Place,
    pub val: u8,
    /// That address as the CPU worked it out (`ea` has a chip's mirrors as one).
    pub addr: u16,
    /// The clock at which an interrupt was entered right after it; `u64::MAX`: none.
    pub entry: u64,
    /// Memory was read as it stood before this clock: that of its start, or later where a
    /// transfer of the RAM expansion came first.
    pub read: u64,
}

/// Who changed a byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Ins(Ins),
    /// An interrupt's entry, after this instruction (what it pushes on the stack).
    Interrupt(Ins),
    /// A transfer of the RAM expansion, started by this instruction.
    Transfer(Ins),
    /// No instruction: a script's or `--poke`'s write, keys typed into the KERNAL's buffer.
    Outside,
}

/// The last change of something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub by: By,
    /// For a byte: the write.
    pub write: Option<Write>,
    /// How many writes from outside came to the same byte after it at the same clock.
    pub later: usize,
}

/// What a source is to its instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// It goes into the value.
    Value,
    Carry,
    /// It only decides which byte was read or written.
    Index,
    Pointer,
    /// A byte of the instruction's own address that the program has changed.
    Operand,
}

/// One thing an instruction's result came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub role: Role,
    pub thing: Thing,
    /// Its value as the instruction used it, and the clock before which that was set.
    pub value: u8,
    pub before: u64,
}

/// How a chain of causes ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// Nothing varied goes in any more: constants, loaded bytes, chip inputs.
    Constant,
    /// Several things that vary went in: these.
    Splits(Vec<Source>),
    /// It was so before the program started.
    Start,
    Outside,
    Interrupt,
    /// What an instruction puts there by itself (a return address, the flags, SP).
    Own(&'static str),
    /// No end within the limit.
    TooLong,
}

/// One step back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub thing: Thing,
    pub value: u8,
    pub change: Change,
    pub sources: Vec<Source>,
    /// How many steps before this one went round a loop already shown.
    pub repeated: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    pub steps: Vec<Step>,
    pub end: End,
    /// Loop steps after the last one shown.
    pub repeated: usize,
}

// ------------------------------------------------------------ instructions

#[derive(Clone, Copy)]
struct Op {
    name: &'static str,
    mode: &'static str,
    len: u8,
    /// The registers it sets (`Reg`'s bits).
    sets: u8,
}

fn ops() -> &'static [Op; 256] {
    static OPS: OnceLock<[Op; 256]> = OnceLock::new();
    OPS.get_or_init(|| {
        std::array::from_fn(|op| {
            let (name, mode) = (NMOS6502.mnemonic(op as u8), NMOS6502.mode(op as u8));
            let len = match mode {
                "imp" | "acc" => 1,
                "abs" | "abx" | "aby" | "ind" | "iax" => 3,
                _ => 2,
            };
            const A: u8 = Reg::A as u8;
            const X: u8 = Reg::X as u8;
            const Y: u8 = Reg::Y as u8;
            const C: u8 = Reg::Carry as u8;
            let sets = match name {
                "LDA" | "TXA" | "TYA" | "PLA" | "ORA" | "AND" | "EOR" | "ANE" => A,
                "LAX" | "LXA" | "LAS" => A | X,
                "LDX" | "TAX" | "TSX" | "INX" | "DEX" => X,
                "LDY" | "TAY" | "INY" | "DEY" => Y,
                "SBX" => X | C,
                "ADC" | "SBC" | "USBC" | "SLO" | "RLA" | "SRE" | "RRA" | "ISB" | "ANC" | "ASR" | "ARR" => A | C,
                "ASL" | "LSR" | "ROL" | "ROR" => if mode == "acc" { A | C } else { C },
                "CMP" | "CPX" | "CPY" | "DCP" | "CLC" | "SEC" | "PLP" | "RTI" => C,
                _ => 0,
            };
            Op { name, mode, len, sets }
        })
    })
}

impl Ins {
    fn op(&self) -> Op {
        ops()[self.bytes[0] as usize]
    }

    fn reg(&self, r: Reg) -> u8 {
        match r {
            Reg::A => self.a,
            Reg::X => self.x,
            Reg::Y => self.y,
            Reg::Carry => self.p & 1,
        }
    }

    /// The instruction the machine is about to run.
    fn next(m: &C64) -> Ins {
        let c = &m.cpu;
        Ins::with(m, m.bus.clock, [c.a, c.x, c.y, c.sp, c.p], c.pc, None, &|a| m.bus.peek(a))
    }

    /// The same instruction once more, after it ran, where something else wrote before it
    /// read: a transfer of the RAM expansion, a script waiting for a read. `own`: its writes.
    fn again(self, m: &C64, op: u8, own: &[Write]) -> Ins {
        let peek = |a: u16| match own.iter().find(|w| !w.dma && w.stored && w.addr == a) {
            Some(w) => w.old,
            None => m.bus.peek(a),
        };
        Ins::with(m, self.clock, [self.a, self.x, self.y, self.sp, self.p], self.pc, Some(op), &peek)
    }

    fn with(m: &C64, clock: u64, [a, x, y, sp, p]: [u8; 5], pc: u16, op: Option<u8>, peek: &dyn Fn(u16) -> u8) -> Ins {
        let b = &m.bus;
        let first = op.unwrap_or_else(|| peek(pc));
        let op = ops()[first as usize];
        let mut bytes = [first, 0, 0];
        for (i, v) in bytes.iter_mut().enumerate().take(op.len as usize).skip(1) {
            *v = peek(pc.wrapping_add(i as u16));
        }
        let kind = |a: u16| match b.space(a) {
            Space::Ram => Kind::Ram,
            Space::Port | Space::Io => Kind::Chip,
            Space::Rom | Space::Cart => Kind::Rom,
        };
        let abs = u16::from_le_bytes([bytes[1], bytes[2]]);
        let word = |z: u8| u16::from_le_bytes([peek(z as u16), peek(z.wrapping_add(1) as u16)]);
        let ea = match op.mode {
            "imm" => pc.wrapping_add(1),
            "abs" | "ind" => abs,
            "abx" => abs.wrapping_add(x as u16),
            "aby" => abs.wrapping_add(y as u16),
            "zpg" => bytes[1] as u16,
            "zpx" => bytes[1].wrapping_add(x) as u16,
            "zpy" => bytes[1].wrapping_add(y) as u16,
            "inx" => word(bytes[1].wrapping_add(x)),
            "iny" => word(bytes[1]).wrapping_add(y as u16),
            _ if matches!(op.name, "PLA" | "PLP" | "RTI") => 0x100 | sp.wrapping_add(1) as u16,
            _ => pc,
        };
        let place = if kind(ea) == Kind::Chip { Place::chip_on(b.reu_mirrors(), ea) } else { Place { addr: ea, kind: kind(ea) } };
        Ins {
            clock,
            pc,
            bytes,
            a,
            x,
            y,
            sp,
            p,
            rom: b.space(pc) == Space::Rom,
            ea: place,
            val: peek(ea),
            addr: ea,
            entry: u64::MAX,
            read: clock,
        }
    }

    /// What its result in `to` came from, or that it came from nothing.
    fn sources(&self, to: Thing) -> Result<Vec<Source>, &'static str> {
        use Reg::{Carry, A, X, Y};
        let op = self.op();
        let src = |role, thing, value| Source { role, thing, value, before: if matches!(thing, Thing::Reg(_)) { self.clock } else { self.read } };
        let reg = |r: Reg| src(if r == Carry { Role::Carry } else { Role::Value }, Thing::Reg(r), self.reg(r));
        let mem = || src(Role::Value, Thing::Byte(self.ea), self.val);
        let mut v = match to {
            Thing::Byte(_) => match op.name {
                "STA" | "PHA" => vec![reg(A)],
                "STX" | "SHX" => vec![reg(X)],
                "STY" | "SHY" => vec![reg(Y)],
                "SAX" | "SHA" | "SHS" => vec![reg(A), reg(X)],
                "ASL" | "LSR" | "INC" | "DEC" | "SLO" | "SRE" | "DCP" | "ISB" => vec![mem()],
                "ROL" | "ROR" | "RLA" | "RRA" => vec![mem(), reg(Carry)],
                "PHP" => return Err("the flags"),
                "JSR" => return Err("its return address"),
                "BRK" => return Err("the return address and flags"),
                _ => return Err("a transfer of the RAM expansion"),
            },
            Thing::Reg(A) => match op.name {
                "LDA" | "LAX" | "LAS" | "PLA" => vec![mem()],
                "TXA" => vec![reg(X)],
                "TYA" => vec![reg(Y)],
                "ORA" | "AND" | "EOR" | "ANC" | "ASR" | "LXA" | "SLO" | "SRE" => vec![reg(A), mem()],
                "ASL" | "LSR" => vec![reg(A)],
                "ROL" | "ROR" => vec![reg(A), reg(Carry)],
                "ANE" => vec![reg(A), reg(X), mem()],
                _ => vec![reg(A), mem(), reg(Carry)], // ADC, SBC, USBC, RLA, RRA, ISB, ARR
            },
            Thing::Reg(X) => match op.name {
                "LDX" | "LAX" | "LAS" => vec![mem()],
                "TAX" => vec![reg(A)],
                "INX" | "DEX" => vec![reg(X)],
                "TSX" => return Err("the stack pointer"),
                "LXA" => vec![reg(A), mem()],
                _ => vec![reg(A), reg(X), mem()], // SBX
            },
            Thing::Reg(Y) => match op.name {
                "LDY" => vec![mem()],
                "TAY" => vec![reg(A)],
                _ => vec![reg(Y)],
            },
            Thing::Reg(Carry) => match op.name {
                "CLC" | "SEC" => return Err("cleared or set by it"),
                "CPX" => vec![reg(X), mem()],
                "CPY" => vec![reg(Y), mem()],
                "CMP" | "DCP" | "ANC" | "ASR" => vec![reg(A), mem()],
                "SBX" => vec![reg(A), reg(X), mem()],
                "ASL" | "LSR" | "ROL" | "ROR" if op.mode == "acc" => vec![reg(A)],
                "ASL" | "LSR" | "ROL" | "ROR" | "SLO" | "RLA" | "SRE" | "PLP" | "RTI" => vec![mem()],
                _ => vec![reg(A), mem(), reg(Carry)],
            },
        };
        // which byte that was
        let used = matches!(to, Thing::Byte(_)) || v.iter().any(|s| s.thing == Thing::Byte(self.ea));
        if used {
            let ptr = |z: u8, target: u16| {
                [(z, target as u8), (z.wrapping_add(1), (target >> 8) as u8)]
                    .map(|(z, b)| src(Role::Pointer, Thing::Byte(Place::zero_page(z)), b))
            };
            match op.mode {
                "abx" | "zpx" => v.push(src(Role::Index, Thing::Reg(X), self.x)),
                "aby" | "zpy" => v.push(src(Role::Index, Thing::Reg(Y), self.y)),
                "inx" => {
                    v.push(src(Role::Index, Thing::Reg(X), self.x));
                    v.extend(ptr(self.bytes[1].wrapping_add(self.x), self.addr));
                }
                "iny" => {
                    v.push(src(Role::Index, Thing::Reg(Y), self.y));
                    v.extend(ptr(self.bytes[1], self.addr.wrapping_sub(self.y as u16)));
                }
                _ => {}
            }
            if !self.rom && !matches!(op.mode, "imm" | "imp" | "acc") {
                for i in 1..op.len as usize {
                    let at = Place::ram(self.pc.wrapping_add(i as u16));
                    v.push(src(Role::Operand, Thing::Byte(at), self.bytes[i]));
                }
            }
        }
        Ok(v)
    }
}

// ------------------------------------------------------------ the recording

/// A bit per address.
type Bits = Box<[u64; 1024]>;

fn bits() -> Bits {
    Box::new([0; 1024])
}

fn set(b: &mut Bits, a: u16) {
    b[(a >> 6) as usize] |= 1 << (a & 63);
}

fn has(b: &Bits, a: u16) -> bool {
    b[(a >> 6) as usize] >> (a & 63) & 1 != 0
}

/// The machine at the start of a stretch, and what happened in it.
struct Point {
    clock: u64,
    m: C64,
    script: Script,
    written: Bits,
    chips: Bits,
    visited: Bits,
    regs: u8,
}

/// A stretch, run again with everything noted.
struct Stretch {
    ins: Vec<Ins>,
    writes: Vec<Write>,
    /// Those no instruction made.
    outside: Vec<Write>,
}

impl Stretch {
    /// The instruction running at `clock`.
    fn at(&self, clock: u64) -> Option<&Ins> {
        self.ins[..self.ins.partition_point(|i| i.clock <= clock)].last()
    }
}

/// A run that can be asked backwards.
pub struct Recording {
    points: Vec<Point>,
    /// Frames from one point to the next, and how many points at most.
    every: u64,
    most: usize,
    /// The machine at the end, and its script.
    m: C64,
    script: Script,
    /// Frame and clock of the program's start.
    start_frame: u64,
    start: u64,
    /// What was changed just before it.
    pokes: Vec<Write>,
    /// Where the program's file went (start, end exclusive).
    loaded: (u16, u32),
    video: Video,
    /// It has a RAM expansion.
    reu: bool,
    cache: Vec<(usize, Rc<Stretch>)>,
}

/// Steps after which a chain of causes is given up.
const LONGEST: usize = 20_000;

impl Recording {
    /// Record `m` from here on: the program's start, with its input `script`, after these
    /// writes (`--poke`). `loaded`: where its file went, as `autostart` gives it.
    pub fn new(mut m: C64, script: Script, pokes: &[Action], loaded: (u16, u32)) -> Recording {
        m.cpu.real_chip = true;
        m.log_all_writes();
        pokes.iter().for_each(|p| p.apply(&mut m.bus));
        let pokes = m.take_outside();
        // a machine is about 1 MB, two with a drive; what sits in the port comes on
        // top, and the disks
        let most = if m.bus.drive.is_some() { 120 } else { 240 };
        let disks = m.bus.drive.as_ref().map_or(0, |d| d.disk_list().iter().map(|(_, g)| g.bytes()).sum::<usize>());
        let most = most.min(1_000_000_000 / (1_000_000 + m.bus.expansion_bytes() + disks + script.bytes())).max(2);
        let mut r = Recording {
            points: Vec::new(),
            every: 4,
            most,
            start_frame: m.bus.frame,
            start: m.bus.clock,
            pokes,
            loaded,
            video: m.bus.video(),
            reu: m.bus.reu_mirrors(),
            m,
            script,
            cache: Vec::new(),
        };
        r.point();
        let reu = r.reu;
        for w in &r.pokes {
            let (at, p) = (Place::of(w, reu), &mut r.points[0]);
            set(if at.kind == Kind::Chip { &mut p.chips } else { &mut p.written }, at.addr);
        }
        r
    }

    fn point(&mut self) {
        self.points.push(Point {
            clock: self.m.bus.clock,
            m: self.m.clone(),
            script: self.script.clone(),
            written: bits(),
            chips: bits(),
            visited: bits(),
            regs: 0,
        });
    }

    /// Run on until the clock reaches `until` or the CPU jams.
    pub fn run_until(&mut self, until: u64) {
        self.cache.clear(); // the last stretch grows
        let ops = ops();
        let mut frame = self.m.bus.frame;
        while self.m.bus.clock < until && !self.m.cpu.jammed {
            if self.m.bus.frame != frame {
                frame = self.m.bus.frame;
                self.note_writes();
                if (frame - self.start_frame).is_multiple_of(self.every) {
                    self.point();
                    if self.points.len() > self.most {
                        self.thin();
                    }
                }
            }
            self.script.poll(&mut self.m);
            let pc = self.m.cpu.pc;
            self.m.step();
            let sets = ops[self.m.ran().0 as usize].sets;
            if let Some(p) = self.points.last_mut() {
                set(&mut p.visited, pc);
                p.regs |= sets;
            }
        }
        self.note_writes();
    }

    fn note_writes(&mut self) {
        let (writes, outside) = (self.m.take_writes(), self.m.take_outside());
        let reu = self.reu;
        let Some(p) = self.points.last_mut() else { return };
        for w in writes.iter().chain(&outside).filter(|w| w.stored) {
            let at = Place::of(w, reu);
            set(if at.kind == Kind::Chip { &mut p.chips } else { &mut p.written }, at.addr);
        }
    }

    /// Keep every second point: those whose frame is a multiple of twice the distance.
    fn thin(&mut self) {
        self.every *= 2;
        let mut kept: Vec<Point> = Vec::with_capacity(self.most);
        for p in std::mem::take(&mut self.points) {
            match kept.last_mut() {
                Some(k) if !(p.m.bus.frame - self.start_frame).is_multiple_of(self.every) => {
                    for (a, b) in [(&mut k.written, &p.written), (&mut k.chips, &p.chips), (&mut k.visited, &p.visited)] {
                        a.iter_mut().zip(b.iter()).for_each(|(a, b)| *a |= b);
                    }
                    k.regs |= p.regs;
                }
                _ => kept.push(p),
            }
        }
        self.points = kept;
    }

    /// The clocks the recording runs from and to.
    pub fn start(&self) -> u64 {
        self.start
    }

    pub fn end(&self) -> u64 {
        self.m.bus.clock
    }

    /// The address at which the CPU jammed, if it did (the recording ends there).
    pub fn jammed(&self) -> Option<u16> {
        self.m.cpu.jammed.then(|| self.m.cpu.pc.wrapping_sub(1))
    }

    /// The clock at which `frame` (from the program start, as c64run counts) begins.
    pub fn frame_clock(&self, frame: u64) -> u64 {
        self.start_frame.saturating_add(frame).saturating_mul(self.video.cycles_per_frame())
    }

    /// Frame (from the program start), raster line and cycle of a clock.
    pub fn when(&self, clock: u64) -> (u64, u16, u8) {
        let (len, per) = (self.video.cycles_per_line(), self.video.cycles_per_frame());
        ((clock / per).saturating_sub(self.start_frame), (clock % per / len) as u16, (clock % len) as u8)
    }

    /// The stretch that holds `clock`.
    fn index(&self, clock: u64) -> usize {
        self.points.partition_point(|p| p.clock <= clock).saturating_sub(1)
    }

    fn stretch(&mut self, i: usize) -> Result<Rc<Stretch>, String> {
        if let Some(k) = self.cache.iter().position(|(n, _)| *n == i) {
            let hit = self.cache.remove(k);
            self.cache.push(hit);
            return Ok(self.cache[self.cache.len() - 1].1.clone());
        }
        let next = self.points.get(i + 1).map_or(&self.m, |p| &p.m);
        let (mut m, mut script) = (self.points[i].m.clone(), self.points[i].script.clone());
        let mut s = Stretch { ins: Vec::new(), writes: Vec::new(), outside: Vec::new() };
        m.ran();
        while m.bus.clock < next.bus.clock {
            script.poll(&mut m);
            let mut ins = Ins::next(&m);
            let (n, other) = (m.logged().0.len(), m.logged().1);
            m.step();
            let (op, chip) = m.ran();
            let (writes, others) = m.logged();
            let own = &writes[n..];
            // (a transfer after an interrupt's entry came after all it read)
            let transfer = own.iter().rfind(|w| w.dma && w.clock < m.entry_at);
            if op != ins.bytes[0] || others != other || transfer.is_some() {
                ins = ins.again(&m, op, own);
            }
            ins.read = transfer.map_or(ins.clock, |w| w.clock + 1);
            ins.entry = m.entry_at;
            match (ins.op().name, chip) {
                ("LDA" | "LAX" | "PLA", _) => ins.val = m.cpu.a,
                ("LDX", _) => ins.val = m.cpu.x,
                ("LDY", _) => ins.val = m.cpu.y,
                (_, Some((a, v))) if a == ins.addr => ins.val = v,
                _ => {}
            }
            s.ins.push(ins);
        }
        s.writes = m.take_writes();
        s.outside = if i == 0 { self.pokes.clone() } else { Vec::new() };
        s.outside.append(&mut m.take_outside());
        let state = |m: &C64| (m.bus.clock, m.instructions, m.cpu.pc, m.cpu.a, m.cpu.x, m.cpu.y, m.cpu.sp, m.cpu.p);
        if state(&m) != state(next) {
            let (a, b) = (state(&m), state(next));
            return Err(format!("the run did not repeat (r65's own fault): {a:?} instead of {b:?}"));
        }
        // six, or fewer long ones
        while self.cache.len() >= 6 || self.cache.iter().map(|c| c.1.ins.len()).sum::<usize>() > 3_000_000 {
            self.cache.remove(0);
        }
        let s = Rc::new(s);
        self.cache.push((i, s.clone()));
        Ok(s)
    }

    /// The machine as the first instruction at or after `clock` begins, with what the input
    /// script does before it.
    pub fn machine_at(&mut self, clock: u64) -> C64 {
        self.machine(clock).0
    }

    fn machine(&self, clock: u64) -> (C64, Script) {
        if clock >= self.end() {
            return (self.m.clone(), self.script.clone());
        }
        let p = &self.points[self.index(clock)];
        let (mut m, mut script) = (p.m.clone(), p.script.clone());
        script.run_until(&mut m, clock);
        script.poll(&mut m); // (asked again, it does nothing more)
        (m, script)
    }

    /// The last instruction that began before `clock`; the first that began at or after it.
    pub fn ins_before(&mut self, clock: u64) -> Result<Option<Ins>, String> {
        let mut i = self.index(clock);
        loop {
            let s = self.stretch(i)?;
            if let Some(ins) = s.ins[..s.ins.partition_point(|x| x.clock < clock)].last() {
                return Ok(Some(*ins));
            }
            if i == 0 {
                return Ok(None);
            }
            i -= 1;
        }
    }

    pub fn ins_from(&mut self, clock: u64) -> Result<Option<Ins>, String> {
        for i in self.index(clock)..self.points.len() {
            let s = self.stretch(i)?;
            if let Some(ins) = s.ins.get(s.ins.partition_point(|x| x.clock < clock)) {
                return Ok(Some(*ins));
            }
        }
        Ok(None)
    }

    /// The last time before `clock` that an instruction at `pc` began.
    pub fn last_visit(&mut self, pc: u16, clock: u64) -> Result<Option<Ins>, String> {
        for i in (0..=self.index(clock)).rev() {
            if has(&self.points[i].visited, pc) {
                let s = self.stretch(i)?;
                let n = s.ins.partition_point(|x| x.clock < clock);
                if let Some(ins) = s.ins[..n].iter().rfind(|x| x.pc == pc) {
                    return Ok(Some(*ins));
                }
            }
        }
        Ok(None)
    }

    /// The first time after `clock`.
    pub fn next_visit(&mut self, pc: u16, clock: u64) -> Result<Option<Ins>, String> {
        for i in self.index(clock)..self.points.len() {
            if has(&self.points[i].visited, pc) {
                let s = self.stretch(i)?;
                let n = s.ins.partition_point(|x| x.clock <= clock);
                if let Some(ins) = s.ins[n..].iter().find(|x| x.pc == pc) {
                    return Ok(Some(*ins));
                }
            }
        }
        Ok(None)
    }

    /// The last write to `at` before `clock`; None: not since the program started.
    pub fn last_write(&mut self, at: Place, clock: u64) -> Result<Option<Change>, String> {
        self.write_before(at, clock, clock.saturating_add(1), 0)
    }

    /// The change of `at` before this one.
    pub fn write_before_that(&mut self, at: Place, c: &Change) -> Result<Option<Change>, String> {
        match c.write {
            None => Ok(None),
            Some(w) if c.by == By::Outside && !w.dma => self.write_before(at, w.clock, w.clock + 1, c.later + 1),
            // (a transfer's first byte comes at the clock of an instruction, after what was
            // written from outside then)
            Some(w) => self.write_before(at, w.clock, w.clock + w.dma as u64, 0),
        }
    }

    /// What no instruction wrote comes before the instruction that begins at its clock; the
    /// last `skip` of those are not wanted.
    fn write_before(&mut self, at: Place, clock: u64, outside: u64, mut skip: usize) -> Result<Option<Change>, String> {
        let reu = self.reu;
        let mut passed = 0;
        if at.kind == Kind::Rom {
            return Ok(None);
        }
        for i in (0..=self.index(clock)).rev() {
            let p = &self.points[i];
            if !has(if at.kind == Kind::Chip { &p.chips } else { &p.written }, at.addr) {
                continue;
            }
            let s = self.stretch(i)?;
            let last = |v: &[Write], t, skip| {
                v[..v.partition_point(|w| w.clock < t)].iter().rev().filter(|w| w.stored && Place::of(w, reu) == at).nth(skip).copied()
            };
            let (cpu, other) = (last(&s.writes, clock, 0), last(&s.outside, outside, skip));
            let later = skip + passed;
            if other.is_none() && skip > 0 {
                // (those at a point's clock can lie on both sides of it)
                let here = s.outside.iter().filter(|w| w.clock < outside && w.stored && Place::of(w, reu) == at).count();
                (skip, passed) = (skip - here, passed + here);
            }
            if let Some(w) = other
                && cpu.is_none_or(|c| c.clock < w.clock)
            {
                return Ok(Some(Change { by: By::Outside, write: other, later: if w.clock + 1 == outside { later } else { 0 } }));
            }
            if let Some(w) = cpu {
                let ins = *s.at(w.clock).ok_or("a write before the first instruction")?;
                let entered = w.clock >= ins.entry;
                let by = match (w.dma, entered) {
                    (true, _) if w.poked => By::Outside,
                    // it runs when the CPU reads again: in the next instruction, or as an
                    // interrupt is entered
                    (true, true) => By::Transfer(ins),
                    (true, false) => self.ins_before(ins.clock)?.map_or(By::Outside, By::Transfer),
                    (false, true) => By::Interrupt(ins),
                    (false, false) => By::Ins(ins),
                };
                return Ok(Some(Change { by, write: cpu, later: 0 }));
            }
        }
        Ok(None)
    }

    /// How many bytes from $0100 up lie on a stack that went round the end of its page: pushed
    /// there, and since then neither pulled nor left behind by a TXS. `sp`: at `clock`. None:
    /// that was too long ago to say.
    fn pushed_below(&mut self, clock: u64, sp: u8) -> Result<Option<usize>, String> {
        // the instruction that pushed each
        let mut slots: Vec<Option<u64>> = vec![];
        while slots.len() <= sp as usize
            && let Some(Change { by, .. }) = self.last_write(Place::ram(0x100 + slots.len() as u16), clock)?
        {
            match by {
                By::Ins(i) if matches!(i.op().name, "PHA" | "PHP" | "JSR" | "BRK") => slots.push(Some(i.clock)),
                By::Interrupt(i) => slots.push(Some(i.clock)),
                _ => break,
            }
        }
        let Some(from) = slots.iter().flatten().min().copied() else { return Ok(Some(0)) };
        let points = self.index(from)..=self.index(clock);
        if points.clone().count() > 200 {
            return Ok(None);
        }
        let mut last: Option<Ins> = None;
        let mut see = |now: u8, at: Option<Ins>| {
            if let Some(i) = last {
                // what it pulled (an interrupt right after it pushes over that)
                let pulled = now.wrapping_sub(i.sp) as i8;
                let set = matches!(i.op().name, "TXS" | "SHS" | "LAS");
                for (a, s) in slots.iter_mut().enumerate() {
                    let gone = set || (a as u8).wrapping_sub(i.sp).wrapping_sub(1) < pulled.max(0) as u8;
                    if gone && s.is_some_and(|s| s < i.clock) {
                        *s = None;
                    }
                }
            }
            last = at;
        };
        for n in points {
            let s = self.stretch(n)?;
            for i in s.ins.iter().filter(|i| i.clock >= from && i.clock < clock) {
                see(i.sp, Some(*i));
            }
        }
        see(sp, None);
        Ok(Some(slots.iter().take_while(|s| s.is_some()).count()))
    }

    /// When the instruction began that ran then.
    fn ins_at(&mut self, clock: u64) -> Result<Option<u64>, String> {
        let i = self.index(clock);
        Ok(self.stretch(i)?.at(clock).map(|i| i.clock))
    }

    /// The VIC's bank (0-3) as CIA 2 selects it: a line that is an input is high.
    fn vic_bank(&mut self, clock: u64) -> Result<u8, String> {
        let v = self.value_at(Place::chip(0xdd00), clock)? | !self.value_at(Place::chip(0xdd02), clock)?;
        Ok(3 - (v & 3))
    }

    /// The instruction that set a register last, of those that began before `clock`.
    pub fn set_by(&mut self, r: Reg, clock: u64) -> Result<Option<Ins>, String> {
        let ops = ops();
        for i in (0..=self.index(clock)).rev() {
            if self.points[i].regs & r as u8 != 0 {
                let s = self.stretch(i)?;
                let n = s.ins.partition_point(|x| x.clock < clock);
                if let Some(ins) = s.ins[..n].iter().rfind(|x| ops[x.bytes[0] as usize].sets & r as u8 != 0) {
                    return Ok(Some(*ins));
                }
            }
        }
        Ok(None)
    }

    pub fn last_change(&mut self, t: Thing, clock: u64) -> Result<Option<Change>, String> {
        match t {
            Thing::Byte(p) => self.last_write(p, clock),
            Thing::Reg(r) => Ok(self.set_by(r, clock)?.map(|i| Change { by: By::Ins(i), write: None, later: 0 })),
        }
    }

    /// The byte at `at` as it was before `clock` (a chip's register: as last written).
    pub fn value_at(&mut self, at: Place, clock: u64) -> Result<u8, String> {
        let v = match self.last_write(at, clock)?.and_then(|c| c.write) {
            Some(w) => w.new,
            None => {
                let b = &self.points[0].m.bus;
                match at.kind {
                    Kind::Rom => b.peek(at.addr),
                    Kind::Ram => b.ram[at.addr as usize],
                    Kind::Chip if at.addr < 2 => b.peek(at.addr),
                    Kind::Chip => b.peek_bank(Bank::Io, at.addr),
                }
            }
        };
        Ok(v & at.mask())
    }

    /// A chip's register on this machine: with a RAM expansion alone in the port, its mirrors
    /// are one too.
    pub fn chip(&self, addr: u16) -> Place {
        Place::chip_on(self.reu, addr)
    }

    /// Has the program changed this byte of its own code? Not if the opcode came with it:
    /// then the code was unpacked, copied or loaded there.
    fn modified(&mut self, at: Place, ins: &Ins) -> Result<bool, String> {
        // (a transfer of the RAM expansion can come right before it is read)
        let last = self.last_write(at, ins.read)?;
        let Some(change @ Change { by, write: Some(w), .. }) = last else { return Ok(false) };
        let opcode = self.last_write(Place::ram(ins.pc), ins.read)?;
        let Some(opcode_change @ Change { by: op_by, write: Some(op), .. }) = opcode else { return Ok(true) };
        const TOGETHER: u64 = 2000;
        // the same copy loop, file, transfer or `--poke`
        let same = match (by, op_by) {
            (By::Ins(a), By::Ins(b)) => a.pc == b.pc,
            (By::Transfer(a), By::Transfer(b)) => a.clock == b.clock,
            // (a transfer that a script started is over before the next instruction)
            (By::Outside, By::Outside) => {
                w.clock == op.clock || w.dma && op.dma && self.ins_at(w.clock)? == self.ins_at(op.clock)?
            }
            _ => false,
        };
        // put there with the opcode, and changed after that
        if w.clock > op.clock
            && let Some(Change { write: Some(first), .. }) = self.write_before_that(at, &change)?
        {
            // `first` was put there after the opcode, or a little before it and not with an
            // earlier one (a loop that copies downwards)
            let before = op.clock.saturating_sub(first.clock);
            let earlier = match before {
                0 | TOGETHER.. => None,
                _ => self.write_before_that(Place::ram(ins.pc), &opcode_change)?.and_then(|c| c.write),
            };
            if first.clock >= op.clock || !same && before < TOGETHER && earlier.is_none_or(|e| e.clock.abs_diff(first.clock) > before) {
                return Ok(true);
            }
        }
        // an unpacker has several such instructions; one that names the byte means it
        let through_pointer = |b: By| matches!(b, By::Ins(i) if !matches!(i.op().mode, "abs" | "zpg"));
        Ok(!same && !(through_pointer(by) && through_pointer(op_by) && w.clock.abs_diff(op.clock) <= TOGETHER))
    }

    /// What a source is that the chip gave, where that is not (or not only) what was
    /// written there last.
    fn input(&mut self, s: &Source) -> Result<Option<&'static str>, String> {
        let Thing::Byte(p) = s.thing else { return Ok(None) };
        if p.kind != Kind::Chip {
            return Ok(None);
        }
        if let Some(i) = p.input() {
            return Ok(Some(i));
        }
        let other = (self.value_at(p, s.before)? ^ s.value) & p.read_back() != 0;
        Ok(match p.addr {
            // memory's three lines can be inputs too, and then read high
            1 if other || self.value_at(Place::chip(0), s.before)? & 7 != 7 => {
                Some("the processor port (lines that $00 makes inputs do not give what was written)")
            }
            _ if other => Some("not what was written there last"),
            _ => None,
        })
    }

    /// `Ins::sources` without the bytes of its own code that nobody changed; those of an
    /// immediate operand stay, as constants (`closed`).
    fn sources(&mut self, ins: &Ins, to: Thing) -> Result<Result<Vec<Source>, &'static str>, String> {
        let mut v = match ins.sources(to) {
            Ok(v) => v,
            Err(own) => return Ok(Err(own)),
        };
        let mut i = 0;
        while i < v.len() {
            let gone = match (v[i].role, v[i].thing) {
                (Role::Operand, Thing::Byte(at)) => !self.modified(at, ins)?,
                _ => false,
            };
            if gone {
                v.remove(i);
            } else {
                i += 1;
            }
        }
        Ok(Ok(v))
    }

    /// Is this a source that leads no further by itself: a constant in the program, a ROM
    /// byte, a chip's input, or a byte as it was when the program started?
    fn ends(&mut self, s: &Source, user: &Ins) -> Result<bool, String> {
        match s.thing {
            Thing::Byte(p) if p.kind == Kind::Rom => Ok(true),
            _ if self.input(s)?.is_some() => Ok(true),
            Thing::Byte(p) if p == Place::ram(user.pc.wrapping_add(1)) && user.op().mode == "imm" => {
                Ok(!self.modified(p, user)?)
            }
            t => Ok(self.last_change(t, s.before)?.is_none()),
        }
    }

    /// Is it a constant, copied here over a few instructions?
    fn constant(&mut self, s: &Source, user: &Ins, budget: &mut u32) -> Result<bool, String> {
        if self.ends(s, user)? {
            // a chip's input varies
            return Ok(self.input(s)?.is_none());
        }
        if *budget == 0 {
            return Ok(false);
        }
        *budget -= 1;
        match self.last_change(s.thing, s.before)? {
            // counted, added, shifted: it varies, even if from a constant
            Some(Change { by: By::Ins(i), .. }) if !copies(&i) || s.role == Role::Operand => Ok(false),
            Some(Change { by: By::Ins(i), .. }) if !loads_from_disk(&i) => match self.sources(&i, s.thing)? {
                Ok(v) => {
                    for s in &v {
                        if !self.constant(s, &i, budget)? {
                            return Ok(false);
                        }
                    }
                    Ok(true)
                }
                Err(_) => Ok(true),
            },
            _ => Ok(true),
        }
    }

    /// Step back from the value `t` had before `clock`, as far as one thing leads to the
    /// next: a copy to what was copied, a sum to its one part that varies, and where the
    /// value itself is constant to the index that chose the place.
    pub fn chain(&mut self, t: Thing, clock: u64) -> Result<Chain, String> {
        self.chain_from(t, clock, None)
    }

    /// The same where the last change of `t` before `clock` is known: `first`.
    fn chain_from(&mut self, t: Thing, clock: u64, mut first: Option<Change>) -> Result<Chain, String> {
        let (mut thing, mut before) = (t, clock);
        let mut steps: Vec<Step> = Vec::new();
        let mut seen: HashSet<(u16, Thing)> = HashSet::new();
        let mut repeated = 0;
        for _ in 0..LONGEST {
            let done = |steps, end, repeated| Ok(Chain { steps, end, repeated });
            let change = match first.take() {
                Some(c) => Some(c),
                None => self.last_change(thing, before)?,
            };
            let Some(change) = change else { return done(steps, End::Start, repeated) };
            let value = match (change.write, thing) {
                (Some(w), Thing::Byte(p)) => w.new & p.mask(),
                (_, Thing::Reg(r)) => self.reg_at(r, before)?,
                _ => 0,
            };
            let mut step = Step { thing, value, change, sources: Vec::new(), repeated: 0 };
            let ins = match change.by {
                By::Ins(i) => i,
                By::Interrupt(_) | By::Transfer(_) | By::Outside => {
                    step.repeated = repeated;
                    steps.push(step);
                    let end = match change.by {
                        By::Outside => End::Outside,
                        By::Transfer(_) => End::Own("the RAM expansion copied it from its memory, whose history isn't recorded"),
                        _ => End::Interrupt,
                    };
                    return done(steps, end, 0);
                }
            };
            let sources = self.sources(&ins, thing)?;
            let new = seen.insert((ins.pc, if let Thing::Byte(p) = thing { Thing::Byte(Place { addr: 0, ..p }) } else { thing }));
            if new {
                step.repeated = std::mem::take(&mut repeated);
                step.sources = sources.clone().unwrap_or_default();
                steps.push(step);
            } else {
                repeated += 1;
            }
            let sources = match sources {
                Ok(_) if loads_from_disk(&ins) => return done(steps, End::Own("a byte of a file: the KERNAL loads it"), repeated),
                Ok(v) => v,
                Err(own) => return done(steps, End::Own(own), repeated),
            };
            // the parts that vary: of the value first, then of the place
            let mut next = None;
            let mut constant = Vec::new();
            let goes_in = |s: &Source| matches!(s.role, Role::Value | Role::Carry);
            for value in [true, false] {
                let mut open = Vec::new();
                for s in sources.iter().filter(|s| goes_in(s) == value) {
                    if self.ends(s, &ins)? {
                        continue;
                    }
                    if self.constant(s, &ins, &mut 30)? {
                        constant.push(*s);
                    } else {
                        open.push(*s);
                    }
                }
                match open.len() {
                    0 => {}
                    1 => next = Some(open[0]),
                    _ => return done(steps, End::Splits(open), repeated),
                }
                if next.is_some() {
                    break;
                }
            }
            // nothing varies: follow the only thing there is
            let next = next.or(if constant.len() == 1 { Some(constant[0]) } else { None });
            let Some(s) = next else { return done(steps, End::Constant, repeated) };
            (thing, before) = (s.thing, s.before);
        }
        Ok(Chain { steps, end: End::TooLong, repeated })
    }

    fn reg_at(&mut self, r: Reg, clock: u64) -> Result<u8, String> {
        Ok(match self.ins_from(clock)? {
            Some(i) => i.reg(r),
            None => {
                let c = &self.m.cpu;
                [c.a, c.x, c.y, c.p & 1][(r as u8).trailing_zeros() as usize]
            }
        })
    }
}

/// Does it only move a value, or set the carry?
fn copies(i: &Ins) -> bool {
    matches!(
        i.op().name,
        "LDA" | "LDX" | "LDY" | "LAX" | "STA" | "STX" | "STY" | "TAX" | "TAY" | "TXA" | "TYA" | "PHA" | "PLA" | "CLC" | "SEC" | "JSR"
    )
}

/// The instruction with which the KERNAL's LOAD stores a byte of the file (`STA ($AE),Y`).
fn loads_from_disk(i: &Ins) -> bool {
    i.rom && i.pc == 0xf51c && i.bytes[..2] == [0x91, 0xae]
}

// ------------------------------------------------------------ pixels

/// The layer a pixel shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// The border; `vertical`: the part above and below the picture.
    Border { vertical: bool },
    /// Sprite `n`; which of its 24 pixels across.
    Sprite { n: u8, pixel: u8 },
    /// The text or bitmap: the video mode (ECM 4, BMM 2, MCM 1), the pixel's bits, the
    /// column (0-39). `lit`: foreground.
    Graphics { mode: u8, bits: u8, column: u8, lit: bool },
    /// The VIC's idle byte ($3FFF of its bank, $39FF with four backgrounds), shown where no
    /// row of characters is.
    Idle { bits: u8 },
    /// Nothing: the background where no graphics come out.
    Empty,
}

/// One byte or register that made a pixel what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cause {
    pub what: &'static str,
    pub place: Place,
    /// Its value then, and the clock before which it was set.
    pub value: u8,
    pub before: u64,
    /// The value found by going back is the one the VIC used (the bits of it that count
    /// here), as far as that could be compared: `checked`.
    pub fits: bool,
    pub checked: bool,
}

/// What a pixel is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelWhy {
    pub x: usize,
    pub y: usize,
    pub color: u8,
    pub line: u16,
    /// The clock at which it was drawn.
    pub clock: u64,
    pub layer: Layer,
    /// The 8565's grey dot: a write to a colour register in that moment.
    pub grey: bool,
    /// The colour's origin first.
    pub causes: Vec<Cause>,
    /// Sprites with a pixel here that the picture hides, or that another one covers.
    pub hidden: Vec<u8>,
}

impl Recording {
    /// What is the pixel `x`, `y` made of in the picture as it is at `clock` (`--shot`'s:
    /// the lines drawn in this frame, below them those of the frame before)?
    pub fn pixel(&mut self, clock: u64, x: usize, y: usize) -> Result<PixelWhy, String> {
        let m = self.machine_at(clock);
        let p = m.bus.pixel(x, y).ok_or_else(|| {
            format!("no pixel {x},{y}: the picture is {} x {}", crate::c64::PIC_W, self.video.picture_height())
        })?;
        if p.start < self.start {
            return Err("that line was drawn before the program started".into());
        }
        // run the time before it again, noting what the VIC fetches: a row's characters are
        // fetched up to eight lines before, more where a program holds them back
        let from = p.start.saturating_sub(self.video.cycles_per_frame()).max(self.start);
        let (mut b, mut script) = self.machine(from);
        b.bus.log_fetches();
        script.run_until(&mut b, m.bus.clock);
        let fetches = b.bus.take_fetches();
        let old = m.bus.has_old_vic();
        let s = p.seen;
        let draw = 14 + x as u64 / 8;
        let at = |d: i32| p.start.saturating_add_signed(d as i64);
        // a colour register's value when it was looked up
        let colored = at(draw as i32 - 1 - (old && x.is_multiple_of(8)) as i32);
        let last = |until: u64, f: &dyn Fn(&Fetched) -> bool| fetches.iter().rfind(|e| e.clock <= until && f(&e.what)).copied();

        let mut why = PixelWhy {
            x,
            y,
            color: p.color,
            line: p.line,
            clock: at(draw as i32),
            layer: Layer::Empty,
            grey: s.grey,
            causes: Vec::new(),
            hidden: (0..8).filter(|&n| s.sprites >> n & 1 != 0 && !(s.sprite_shows && s.border.is_none() && s.top == n as usize)).collect(),
        };
        // with the value the VIC used there, and the bits of it that count
        type Used = Option<(u8, u8)>;
        let mut causes: Vec<(&'static str, Place, u64, Used)> = Vec::new();
        let all = |v: u8| Some((v, 0xff));
        let reg = |r: u16| Place::chip(0xd000 | r);
        if s.code >= 0x20 {
            let what = if s.border.is_some() { "border colour" } else if s.sprite_shows { "sprite colour" } else { "background colour" };
            causes.push((what, reg(s.code as u16), colored, (!s.grey).then_some((p.color, 0xff))));
        }
        // the register bits a pixel used are those of its own draw or of one or two before
        // it (which, depends on the chip and the pixel); a bit that is off counts where the
        // program has written the register
        let mut switches: Vec<(&'static str, u16, u8, u8)> = Vec::new();
        let place = |f: &Fetch| Place { addr: f.addr, kind: if f.place == FetchedFrom::Ram { Kind::Ram } else { Kind::Rom } };
        // fetches whose bank counts
        let mut banks: Vec<(&'static str, Fetch)> = Vec::new();
        if let Some(vertical) = s.border {
            why.layer = Layer::Border { vertical };
        } else if s.sprite_shows {
            let n = s.top;
            let px = s.sprite_pixel[n];
            why.layer = Layer::Sprite { n: n as u8, pixel: px };
            let loaded = at(s.loaded[n].saturating_sub(1).max(-(self.video.cycles_per_frame() as i32)));
            let i = (px / 8).min(2);
            if let Some(d) = last(loaded, &|w| matches!(w, Fetched::Sprite { n: m, i: k, .. } if *m as usize == n && *k == i)) {
                if !matches!(d.what, Fetched::Sprite { bus: true, .. }) {
                    causes.push(("sprite data", place(&d), d.clock, all(d.value)));
                }
                if let Some(q) = last(loaded, &|w| matches!(w, Fetched::Pointer { n: m } if *m as usize == n)) {
                    causes.push(("sprite pointer", place(&q), q.clock, all(q.value)));
                    causes.push(("where the pointers are", reg(0x18), q.clock, Some(((q.addr >> 6) as u8, 0xf0))));
                    banks.push(("VIC bank (pointer)", q));
                }
                banks.push(("VIC bank", d));
                if let Some(y) = last(loaded, &|w| matches!(w, Fetched::Begins { n: m } if *m as usize == n)) {
                    causes.push(("sprite Y", reg(2 * n as u16 + 1), y.clock, all(y.value)));
                    causes.push(("sprites on", reg(0x15), y.clock, Some((1 << n, 1 << n))));
                }
            }
            switches.push(("sprite multicolour", 0x1c, s.controls[1], 1 << n));
            switches.push(("sprite double width", 0x1d, s.controls[2], 1 << n));
            if self.value_at(reg(0x17), loaded)? >> n & 1 != 0 || self.last_write(reg(0x17), loaded)?.is_some() {
                causes.push(("sprite double height", reg(0x17), loaded, None));
            }
            if s.fetch.is_some() && s.bits & 2 != 0 {
                switches.push(("sprite in front of the picture", 0x1b, s.controls[0], 1 << n));
            }
            if s.began[n] != i32::MIN {
                causes.push(("sprite X", reg(2 * n as u16), at(s.began[n] - 1), all(s.sprite_x[n] as u8)));
                causes.push(("sprite X, bit 8", reg(0x10), at(s.began[n] - 1), Some((((s.sprite_x[n] >> 8) as u8) << n, 1 << n))));
            }
        } else if let Some((col, index)) = s.fetch {
            let g = last(u64::MAX, &|w| matches!(w, Fetched::Graphic { .. })).and(
                fetches.iter().find(|e| e.clock == p.start + 15 + col as u64 && matches!(e.what, Fetched::Graphic { .. })),
            );
            let lit = s.bits & 2 != 0;
            let mode = s.mode >> 2;
            // the mode that chose the address can be another than the one that drew
            let mut mixed = false;
            if let Some(g) = g {
                for clock in [g.clock - 1, g.clock] {
                    mixed |= (self.value_at(reg(0x11), clock)? & 0x20 != 0) != (mode & 2 != 0);
                }
            }
            let glyph = match (mixed, mode & 2 != 0) {
                (true, _) => "pixels, read as the mode changed",
                (_, true) => "bitmap byte",
                _ => "character's pixels",
            };
            match index {
                None => {
                    why.layer = Layer::Idle { bits: s.bits };
                    if let Some(g) = g {
                        causes.push(("idle byte", place(g), g.clock, all(g.value)));
                        banks.push(("VIC bank", *g));
                    }
                }
                Some(j) => {
                    why.layer = Layer::Graphics { mode, bits: s.bits, column: col as u8, lit };
                    let cell = last(p.start + 15 + col as u64, &|w| matches!(w, Fetched::Matrix { j: k, .. } if *k as usize == j));
                    let (mut code, mut color) = (None, None);
                    if let Some(f) = cell
                        && let Fetched::Matrix { color: c, open: false, .. } = f.what
                    {
                        let what = if mode & 2 != 0 { "colours of the cell" } else { "character" };
                        code = Some((what, place(&f), f.clock, all(f.value)));
                        color = Some(("colour RAM", Place::chip(0xd800 | f.addr & 0x3ff), f.clock, all(c)));
                    }
                    let glyph = g.map(|g| (glyph, place(g), g.clock, all(g.value)));
                    // what the colour came from goes first
                    if s.code < 0x20 {
                        let from_code = mode & 2 != 0 && !(mode == 3 && s.bits == 3);
                        let (first, second) = if from_code { (code, color) } else { (color, code) };
                        causes.extend(first);
                        causes.extend(glyph);
                        if !from_code {
                            causes.extend(second);
                        }
                    } else {
                        causes.extend(glyph);
                        if mode & 2 == 0 {
                            causes.extend(code);
                        }
                        // in multicolour text it says which characters have four colours
                        if mode & 3 == 1 {
                            causes.extend(color);
                        }
                    }
                    // the row's characters came up to eight lines before the pixels
                    let cell = cell.filter(|f| matches!(f.what, Fetched::Matrix { open: false, .. }));
                    if let Some(f) = cell {
                        causes.push(("where the screen is", reg(0x18), f.clock, Some(((f.addr >> 6) as u8, 0xf0))));
                    }
                    if let Some(g) = g {
                        let used = (!mixed).then_some(((g.addr >> 10) as u8, if mode & 2 != 0 { 8 } else { 14 }));
                        let what = match (mixed, mode & 2 != 0) {
                            (true, _) => "where bitmap and characters are",
                            (_, true) => "where the bitmap is",
                            _ => "where the characters are",
                        };
                        causes.push((what, reg(0x18), g.clock, used));
                        banks.push(("VIC bank", *g));
                    }
                    if let Some(f) = cell {
                        banks.push(("VIC bank (screen)", f));
                    }
                    // the mode bits of a cycle's draw come from the cycle before; MCM from
                    // its fifth pixel on from its own, on the old VIC ECM and BMM too (there
                    // a mode goes off two pixels later)
                    let late = x % 8 >= 4;
                    let used = (mode & 6) << 4;
                    let mut d11 = at(s.drawn - (!late || !old) as i32);
                    if late && old && x % 8 < 6 && used & !self.value_at(reg(0x11), d11)? != 0 {
                        d11 = at(s.drawn - 1);
                    }
                    causes.push(("mode, vertical scroll", reg(0x11), d11, Some((used, 0x60))));
                    causes.push(("mode, horizontal scroll", reg(0x16), at(s.drawn - !late as i32), Some(((mode & 1) << 4, 0x10))));
                }
            }
        }
        // sprites the picture hides
        if s.border.is_none() && !s.sprite_shows && s.sprites != 0 {
            switches.push(("sprite behind the picture", 0x1b, s.controls[0], 1 << s.top));
        }
        for (what, r, used, bit) in switches {
            if used & bit == 0 && self.last_write(reg(r), at(draw as i32))?.is_none() {
                continue;
            }
            let mut before = at(draw as i32 - 1);
            for t in [before, at(draw as i32), at(draw as i32 - 2)] {
                if (self.value_at(reg(r), t)? ^ used) & bit == 0 {
                    before = t;
                    break;
                }
            }
            causes.push((what, reg(r), before, Some((used & bit, bit))));
        }
        let mut told: Option<(u16, Option<Change>, Option<Change>)> = None;
        for (what, f) in banks {
            let (port, dir) = (Place::chip(0xdd00), Place::chip(0xdd02));
            let this = (f.addr >> 14, self.last_write(port, f.clock)?, self.last_write(dir, f.clock)?);
            // the same bank from the same writes: once
            if told == Some(this) {
                continue;
            }
            let v = self.value_at(port, f.clock)?;
            let right = self.vic_bank(f.clock)? as u16 == f.addr >> 14;
            causes.push((what, port, f.clock, all(if right { v } else { !v })));
            if this.2.is_some() {
                causes.push(("VIC bank's lines as outputs", dir, f.clock, None));
            }
            told = Some(this);
        }
        for (what, place, before, want) in causes {
            let found = if place.kind == Kind::Rom { want.map_or(0, |w| w.0) } else { self.value_at(place, before)? };
            let fits = want.is_none_or(|(w, bits)| (w ^ found) & bits & place.mask() == 0);
            why.causes.push(Cause { what, place, value: found, before, fits, checked: want.is_some() });
        }
        Ok(why)
    }
}

// ------------------------------------------------------------ questions in words

/// One line of an answer: as text, and as a JSON object (always with `"answer"`, its kind,
/// and `"text"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub json: String,
}

enum J {
    N(u64),
    S(String),
    B(bool),
}

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn line(kind: &str, text: String, fields: Vec<(&'static str, J)>) -> Line {
    let mut json = format!("{{\"answer\":{},\"text\":{}", quote(kind), quote(&text));
    for (k, v) in fields {
        let v = match v {
            J::N(n) => n.to_string(),
            J::S(s) => quote(&s),
            J::B(b) => b.to_string(),
        };
        json.push_str(&format!(",\"{k}\":{v}"));
    }
    json.push('}');
    Line { text, json }
}

/// What a number in an answer stands for.
#[derive(Clone, Copy)]
struct Handle {
    thing: Thing,
    before: u64,
    /// The change that gave it this value, where the answer named one.
    change: Option<Change>,
    /// Where `go #n` goes.
    clock: u64,
}

/// A recording, the moment looked at, and the questions of `c64back` ([`HELP`]).
pub struct Session {
    pub rec: Recording,
    labels: Labels,
    dis: Disassembler,
    now: u64,
    handles: Vec<Handle>,
}

pub const HELP: &str = "\
where am I (the moment looked at; at first the end of the run)
  go TIME            f120 (frame 120 after the program's start, its first instruction),
                     f120:51 (its raster line 51), +1 or -1 (frames), start, end, a clock,
                     #3 (where number 3 of an answer was)
  back [N]           N instructions back (1); forward [N]
  visit ADDR         back to the last time ADDR ran; next ADDR: on to the next time
  regs               registers, the next instruction, the VIC's state
  stack [N]          the N topmost bytes on the stack (16), and who put them there
  trace [N]          the N instructions before (20)
what did it
  who PLACE [N]      who wrote PLACE last (the last N times)
  from THING         where its value came from, step by step; THING: a PLACE, a, x, y, carry,
                     or #3, a number of an answer
  pixel X,Y          what this pixel of the picture is made of, and who wrote each part
look
  peek PLACE[:N]     N bytes (16)
  disasm [ADDR] [N]  N instructions (10) from ADDR, else from here
  text               the text screen
  shot FILE.png      the picture
  help, quit
PLACE and ADDR: $0400, 1024, a label of --labels; $d000-$dfff is the chips and colour RAM there,
ram:$d000 the RAM below them.";

const COLORS: [&str; 16] = [
    "black", "white", "red", "cyan", "purple", "green", "blue", "yellow", "orange", "brown", "light red", "dark grey",
    "grey", "light green", "light blue", "light grey",
];

fn chip_name(a: u16) -> String {
    let n = a & 0x3f;
    match a {
        0x0000 | 0x0001 => "processor port".into(),
        0xd000..=0xd00f => format!("sprite {} {}", n / 2, if n & 1 == 0 { "X" } else { "Y" }),
        0xd010 => "sprites, X bit 8".into(),
        0xd011 => "VIC mode, vertical scroll".into(),
        0xd012 => "raster line".into(),
        0xd015 => "sprites on".into(),
        0xd016 => "VIC mode, horizontal scroll".into(),
        0xd017 => "sprites double height".into(),
        0xd018 => "screen and character address".into(),
        0xd019 | 0xd01a => "VIC interrupts".into(),
        0xd01b => "sprites behind the picture".into(),
        0xd01c => "sprites multicolour".into(),
        0xd01d => "sprites double width".into(),
        0xd01e | 0xd01f => "sprite collisions".into(),
        0xd020 => "border colour".into(),
        0xd021..=0xd024 => format!("background colour {}", n - 0x21),
        0xd025 | 0xd026 => format!("sprites' multicolour {}", n - 0x25),
        0xd027..=0xd02e => format!("sprite {} colour", n - 0x27),
        0xd400..=0xd7ff => "SID".into(),
        0xd800..=0xdbe7 => format!("colour RAM, row {} column {}", (a - 0xd800) / 40, (a - 0xd800) % 40),
        0xd800..=0xdbff => "colour RAM".into(),
        0xdc00..=0xdcff => "CIA 1".into(),
        0xdd00 => "CIA 2, VIC bank".into(),
        0xdd02 => "CIA 2, which lines of $dd00 are outputs".into(),
        0xdd00..=0xddff => "CIA 2".into(),
        _ => "chip".into(),
    }
}

impl Session {
    pub fn new(rec: Recording, labels: Labels) -> Session {
        let mut p = AddressParser::new();
        labels.names().for_each(|(a, n)| p.set_label(n, a as u64));
        Session { now: rec.end(), rec, labels, dis: Disassembler::with(NMOS6502, p), handles: Vec::new() }
    }

    /// The clock of the moment looked at.
    pub fn now(&self) -> u64 {
        self.now
    }

    fn handle(&mut self, thing: Thing, before: u64, change: Option<Change>) -> usize {
        self.handles.push(Handle { thing, before, change, clock: change.as_ref().map_or(before, change_clock) });
        self.handles.len()
    }

    fn number(&self, t: &str) -> Result<Option<Handle>, String> {
        let Some(n) = t.strip_prefix('#') else { return Ok(None) };
        let h = n.parse::<usize>().ok().and_then(|n| self.handles.get(n.wrapping_sub(1)));
        h.copied().map(Some).ok_or(format!("no answer has the number {t}"))
    }

    fn addr(&self, t: &str) -> Result<u16, String> {
        self.labels.address(t).ok_or(format!("not an address or a label: {t}"))
    }

    fn place(&self, t: &str) -> Result<Place, String> {
        let (ram, t) = t.strip_prefix("ram:").map_or((false, t), |t| (true, t));
        let (io, t) = t.strip_prefix("io:").map_or((false, t), |t| (true, t));
        let a = self.addr(t)?;
        if a < 2 && ram {
            return Err(format!("the RAM below the port at ${a:04x} isn't recorded (every write to the port puts the VIC's byte there)"));
        }
        if ram {
            return Ok(Place::ram(a));
        }
        if a < 2 || (0xd000..0xe000).contains(&a) {
            Ok(self.rec.chip(a))
        } else if io {
            Err(format!("no chip at ${a:04x}"))
        } else {
            Ok(Place::ram(a))
        }
    }

    fn time(&self, t: &str) -> Result<u64, String> {
        if let Some(h) = self.number(t)? {
            return Ok(h.clock);
        }
        let bad = || format!("not a time: {t} (f120, f120:51, +1, -1, start, end, #3 or a clock)");
        let per = self.rec.video.cycles_per_frame();
        let clock = match t {
            "start" => self.rec.start,
            "end" => self.rec.end(),
            _ => {
                if let Some(f) = t.strip_prefix('f') {
                    let (f, l) = f.split_once(':').unwrap_or((f, "0"));
                    let (f, l): (u64, u64) = (f.parse().map_err(|_| bad())?, l.parse().map_err(|_| bad())?);
                    if l >= self.rec.video.lines_per_frame() as u64 {
                        return Err(format!("no raster line {l}"));
                    }
                    self.rec.frame_clock(f).saturating_add(l * self.rec.video.cycles_per_line())
                } else if let Some(n) = t.strip_prefix('+') {
                    self.now.saturating_add(n.trim_end_matches('f').parse::<u64>().map_err(|_| bad())?.saturating_mul(per))
                } else if let Some(n) = t.strip_prefix('-') {
                    self.now.saturating_sub(n.trim_end_matches('f').parse::<u64>().map_err(|_| bad())?.saturating_mul(per))
                } else {
                    t.parse().map_err(|_| bad())?
                }
            }
        };
        Ok(clock.max(self.rec.start))
    }

    fn when(&self, clock: u64) -> String {
        let (f, l, c) = self.rec.when(clock);
        format!("frame {f}, line {l}, cycle {c}")
    }

    fn time_fields(&self, clock: u64) -> Vec<(&'static str, J)> {
        let (f, l, c) = self.rec.when(clock);
        vec![("clock", J::N(clock)), ("frame", J::N(f)), ("line", J::N(l as u64)), ("cycle", J::N(c as u64))]
    }

    fn code(&self, i: &Ins) -> String {
        let mem = |a: u16| i.bytes[(a.wrapping_sub(i.pc) as usize).min(2)];
        if i.rom { Disassembler::new().instruction_at(mem, i.pc).1 } else { self.dis.instruction_at(mem, i.pc).1 }
    }

    /// `$c012 draw+$3  STA $0428,X`
    fn ins(&self, i: &Ins) -> String {
        let name = self.labels.name(i.pc, i.rom);
        let name = if name.starts_with('$') { if i.rom { " (ROM)".into() } else { String::new() } } else { format!(" {name}") };
        format!("${:04x}{name}  {}", i.pc, self.code(i))
    }

    fn ins_fields(&self, i: &Ins) -> Vec<(&'static str, J)> {
        let mut v = vec![("pc", J::N(i.pc as u64)), ("instruction", J::S(self.code(i))), ("rom", J::B(i.rom))];
        if let Some(l) = (!i.rom).then(|| self.labels.name(i.pc, false)).filter(|n| !n.starts_with('$')) {
            v.push(("label", J::S(l)));
        }
        v
    }

    /// `$0428 (screen, row 1 column 0)`
    fn name(&mut self, t: Thing, clock: u64) -> Result<String, String> {
        let p = match t {
            Thing::Reg(Reg::Carry) => return Ok("the carry".into()),
            Thing::Reg(r) => return Ok(format!("{r:?}")),
            Thing::Byte(p) => p,
        };
        let what = match p.kind {
            Kind::Chip => chip_name(p.addr),
            Kind::Rom => "ROM".into(),
            Kind::Ram => match self.labels.at(p.addr) {
                // two names for one byte may be the mistake looked for
                Some(l) => {
                    let mut v: Vec<&str> = self.labels.all_at(p.addr).filter(|&n| n != l).collect();
                    v.insert(0, l);
                    v.dedup();
                    if v.len() > 4 { l.to_string() } else { v.join(" = ") }
                }
                None if (0x100..0x200).contains(&p.addr) => "stack".into(),
                None => {
                    let d018 = self.rec.value_at(Place::chip(0xd018), clock)?;
                    let base = self.rec.vic_bank(clock)? as u16 * 0x4000 + (d018 >> 4) as u16 * 0x400;
                    match p.addr.wrapping_sub(base) {
                        n @ 0..1000 => format!("screen, row {} column {}", n / 40, n % 40),
                        n @ 0x3f8..0x400 => format!("sprite {} pointer", n - 0x3f8),
                        _ => match self.labels.name(p.addr, false) {
                            n if n.starts_with('$') => String::new(),
                            n => n,
                        },
                    }
                }
            },
        };
        let ram = if p.kind == Kind::Ram && (0xd000..0xe000).contains(&p.addr) { "ram:" } else { "" };
        Ok(format!("{ram}${:04x}{}", p.addr, if what.is_empty() { what } else { format!(" ({what})") }))
    }

    /// Why a byte has a value nobody wrote.
    fn unwritten(&self, p: Place) -> String {
        let (from, to) = self.rec.loaded;
        match p.kind {
            Kind::Rom => "in ROM (or a cartridge)".into(),
            Kind::Ram if p.addr >= from && (p.addr as u32) < to => {
                format!("as loaded from the program's file (its byte {} after the load address)", p.addr - from)
            }
            _ => "not written since the program started".into(),
        }
    }

    /// `written by ...`, `set by ...`
    fn by(&self, c: &Change) -> String {
        match c.by {
            By::Ins(i) => {
                let clock = c.write.map_or(i.clock, |w| w.clock);
                format!("{}   [{}]", self.ins(&i), self.when(clock))
            }
            By::Interrupt(i) => format!(
                "an interrupt's entry (return address, flags) after {}   [{}]",
                self.ins(&i),
                self.when(c.write.map_or(i.clock, |w| w.clock))
            ),
            By::Transfer(i) => format!(
                "a transfer of the RAM expansion, started by {}   [{}]",
                self.ins(&i),
                self.when(c.write.map_or(i.clock, |w| w.clock))
            ),
            By::Outside => {
                format!("no instruction: a key typed, or a write of --input or --poke   [{}]", self.when(c.write.map_or(0, |w| w.clock)))
            }
        }
    }

    fn change_fields(&self, c: &Change) -> Vec<(&'static str, J)> {
        let mut v = Vec::new();
        let (by, i) = match c.by {
            By::Ins(i) => ("instruction", Some(i)),
            By::Interrupt(i) => ("interrupt", Some(i)),
            By::Transfer(i) => ("transfer", Some(i)),
            By::Outside => ("outside", None),
        };
        v.push(("by", J::S(by.into())));
        v.extend(self.time_fields(c.write.map(|w| w.clock).or(i.map(|i| i.clock)).unwrap_or(0)));
        if let Some(i) = i {
            v.extend(self.ins_fields(&i));
        }
        if let Some(w) = c.write {
            v.push(("old", J::N(w.old as u64)));
            v.push(("new", J::N(w.new as u64)));
        }
        v
    }

    fn at_now(&mut self) -> Result<Line, String> {
        let (at, now) = (self.when(self.now), self.now);
        let mut f = self.time_fields(now);
        let text = match self.rec.ins_from(now)? {
            Some(i) => {
                self.now = i.clock;
                f = self.time_fields(i.clock);
                f.extend(self.ins_fields(&i));
                format!("{}: next is {}", self.when(i.clock), self.ins(&i))
            }
            None => match self.rec.jammed() {
                Some(pc) => format!("{at}: the end, the CPU has jammed at ${pc:04x}"),
                None => format!("{at}: the end of the run"),
            },
        };
        Ok(line("now", text, f))
    }

    /// Carry out one command ([`HELP`]) or several, separated by `;`.
    pub fn command(&mut self, text: &str) -> Result<Vec<Line>, String> {
        let mut out = Vec::new();
        for c in text.split(';') {
            self.one(c.trim(), &mut out)?;
        }
        Ok(out)
    }

    fn one(&mut self, text: &str, out: &mut Vec<Line>) -> Result<(), String> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let Some(&verb) = words.first() else { return Ok(()) };
        let arg = words.get(1).copied();
        let most = match verb {
            "regs" | "text" | "help" => 0,
            "who" | "disasm" => 2,
            _ => 1,
        };
        // a file's name may have spaces
        if words.len() > most + 1 && verb != "shot" {
            return Err(format!("{verb}: too much: {text}"));
        }
        let need = |what: &str| arg.ok_or(format!("{verb} wants {what}"));
        let count = |t: Option<&str>, default: usize| match t {
            None => Ok(default),
            Some(t) => t.parse::<usize>().ok().filter(|&n| n > 0).ok_or(format!("{verb}: not a number: {t}")),
        };
        // what is listed line by line
        let lines = |t: Option<&str>, default: usize| match count(t, default)? {
            n if n > 0x10000 => Err(format!("{verb}: at most 65536 at a time, not {n}")),
            n => Ok(n),
        };
        match verb {
            "go" => {
                self.now = self.time(need("a time")?)?.min(self.rec.end());
                out.push(self.at_now()?);
            }
            "back" | "b" => {
                for _ in 0..count(arg, 1)? {
                    match self.rec.ins_before(self.now)? {
                        Some(i) => self.now = i.clock,
                        None => break,
                    }
                }
                out.push(self.at_now()?);
            }
            "forward" | "f" => {
                for _ in 0..count(arg, 1)? {
                    match self.rec.ins_from(self.now + 1)? {
                        Some(i) => self.now = i.clock,
                        None => {
                            self.now = self.rec.end();
                            break;
                        }
                    }
                }
                out.push(self.at_now()?);
            }
            "visit" | "next" => {
                let pc = self.addr(need("an address")?)?;
                let hit = if verb == "visit" { self.rec.last_visit(pc, self.now)? } else { self.rec.next_visit(pc, self.now)? };
                match hit {
                    Some(i) => {
                        self.now = i.clock;
                        out.push(self.at_now()?);
                    }
                    None => {
                        let when = if verb == "visit" { "before" } else { "after" };
                        out.push(line("none", format!("no instruction at ${pc:04x} ran {when} this"), vec![("pc", J::N(pc as u64))]));
                    }
                }
            }
            "regs" => self.regs(out)?,
            "stack" => {
                let sp = self.rec.machine_at(self.now).cpu.sp;
                let n = count(arg, 16)?;
                let mut depth = 0xff - sp as usize;
                // it goes round: what was pushed at $0100 and is still there lies beyond $01ff
                let below = self.rec.pushed_below(self.now, sp)?;
                depth += below.unwrap_or(0);
                for k in 0..depth.min(n) {
                    self.who(Place::ram(0x100 | sp.wrapping_add(k as u8).wrapping_add(1) as u16), 1, out)?;
                }
                let round = match below {
                    Some(0) => "",
                    Some(_) => ", round the end of the page",
                    None => " up to $01ff (it may go round: $0100 was pushed too, long before)",
                };
                let text = match depth.saturating_sub(n) {
                    0 => format!("SP=${sp:02x}: {depth} byte{} on the stack{round}", if depth == 1 { "" } else { "s" }),
                    left => format!("... and {left} more{round}; SP=${sp:02x}"),
                };
                out.push(line("stack", text, vec![("sp", J::N(sp as u64))]));
            }
            "trace" => {
                let mut v = Vec::new();
                let mut t = self.now;
                for _ in 0..lines(arg, 20)? {
                    let Some(i) = self.rec.ins_before(t)? else { break };
                    t = i.clock;
                    v.push(i);
                }
                for i in v.iter().rev() {
                    let regs = format!("A={:02x} X={:02x} Y={:02x} SP={:02x} P={:02x}", i.a, i.x, i.y, i.sp, i.p);
                    let mut f = self.time_fields(i.clock);
                    f.extend(self.ins_fields(i));
                    f.extend([("a", i.a), ("x", i.x), ("y", i.y), ("sp", i.sp), ("p", i.p)].map(|(k, v)| (k, J::N(v as u64))));
                    let irq = if i.entry == u64::MAX { "" } else { "   then an interrupt" };
                    out.push(line("ran", format!("{:<44} {regs}   [{}]{irq}", self.ins(i), self.when(i.clock)), f));
                }
                out.push(self.at_now()?);
            }
            "who" => {
                let at = self.place(need("an address")?)?;
                self.who(at, lines(words.get(2).copied(), 1)?, out)?;
            }
            "from" => {
                let t = need("an address, a, x, y, carry or #n")?;
                let (thing, before, change) = match (self.number(t)?, t) {
                    (Some(h), _) => (h.thing, h.before, h.change),
                    (_, "a" | "A") => (Thing::Reg(Reg::A), self.now, None),
                    (_, "x" | "X") => (Thing::Reg(Reg::X), self.now, None),
                    (_, "y" | "Y") => (Thing::Reg(Reg::Y), self.now, None),
                    (_, "carry") => (Thing::Reg(Reg::Carry), self.now, None),
                    _ => (Thing::Byte(self.place(t)?), self.now, None),
                };
                self.from(thing, before, change, out)?;
            }
            "pixel" => {
                let t = need("X,Y")?;
                let xy = t.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
                let (x, y) = xy.ok_or(format!("pixel wants X,Y as in the picture file (0,0 is the top left): {t}"))?;
                self.pixel(x, y, out)?;
            }
            "peek" => {
                let t = need("an address")?;
                // ram: and io: have their colon first
                let (t, n) = match t.rsplit_once(':') {
                    Some((a, n)) if a != "ram" && a != "io" => (a, count(Some(n), 16)?.min(0x10000)),
                    _ => (t, 16),
                };
                // as asked for, not a mirror's first; each byte is a chip's or the RAM's
                let ram = t.strip_prefix("ram:");
                if ram.is_none() {
                    self.place(t)?;
                }
                let from = self.addr(ram.unwrap_or(t).trim_start_matches("io:"))?;
                let m = self.rec.machine_at(self.now);
                for row in 0..n.div_ceil(16) {
                    let a = from.wrapping_add(16 * row as u16);
                    let v: Vec<String> = (0..16.min(n - 16 * row) as u16)
                        .map(|i| a.wrapping_add(i))
                        .map(|a| match a {
                            _ if ram.is_some() => m.bus.ram[a as usize],
                            0 | 1 => m.bus.peek(a),
                            _ => m.bus.peek_bank(Bank::Io, a),
                        })
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    out.push(line("bytes", format!("${a:04x}  {}", v.join(" ")), vec![("addr", J::N(a as u64)), ("bytes", J::S(v.join("")))]));
                }
            }
            "disasm" => {
                let m = self.rec.machine_at(self.now);
                let mut pc = arg.map_or(Ok(m.cpu.pc), |a| self.addr(a))?;
                for _ in 0..lines(words.get(2).copied(), 10)? {
                    let (len, t) = self.dis.instruction_at(|a| m.bus.peek(a), pc);
                    let label = self.labels.at(pc).map_or(String::new(), |l| format!("{l}: "));
                    out.push(line("code", format!("${pc:04x}  {label}{t}"), vec![("pc", J::N(pc as u64)), ("instruction", J::S(t))]));
                    pc = pc.wrapping_add(len);
                }
            }
            "text" => {
                let m = self.rec.machine_at(self.now);
                out.extend(m.screen_text_shown().lines().map(|l| line("screen", l.trim_end().to_string(), vec![])));
            }
            "shot" => {
                let file = text[4..].trim();
                if file.is_empty() {
                    return Err("shot wants a file name".into());
                }
                let mut m = self.rec.machine_at(self.now);
                m.save_png(std::path::Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
                out.push(line("shot", format!("{file}: the picture at {}", self.when(self.now)), self.time_fields(self.now)));
            }
            "help" => out.extend(HELP.lines().map(|l| line("help", l.into(), vec![]))),
            _ => return Err(format!("no such command: {verb} (help lists them)")),
        }
        Ok(())
    }

    fn regs(&mut self, out: &mut Vec<Line>) -> Result<(), String> {
        out.push(self.at_now()?);
        let m = self.rec.machine_at(self.now);
        let c = &m.cpu;
        let flags: String = (0..8).rev().map(|i| if c.p >> i & 1 != 0 { b"CZIDB-VN"[i] as char } else { '.' }).collect();
        let f = [("a", c.a), ("x", c.x), ("y", c.y), ("sp", c.sp), ("p", c.p)].map(|(k, v)| (k, J::N(v as u64)));
        let text = format!("A=${:02x} X=${:02x} Y=${:02x} SP=${:02x} {flags}  port $01=${:02x}", c.a, c.x, c.y, c.sp, m.bus.peek(1));
        out.push(line("registers", text, f.into()));
        let v = |r: u16| self.rec.value_at(Place::chip(0xd000 | r), self.now);
        let mut v = { let mut v = v; move |r| v(r) };
        let (d11, d16, d18, on) = (v(0x11)?, v(0x16)?, v(0x18)?, v(0x15)?);
        let (border, back) = (v(0x20)?, v(0x21)?);
        let bank = self.rec.vic_bank(self.now)? as u16 * 0x4000;
        let screen = bank + (d18 >> 4) as u16 * 0x400;
        let mode = mode_name((d11 >> 4 & 6) | (d16 >> 4 & 1));
        let chars = if d11 & 0x20 != 0 { bank + (d18 & 8) as u16 * 0x400 } else { bank + (d18 & 14) as u16 * 0x400 };
        let text = format!(
            "VIC: {mode}, {}screen ${screen:04x}, {} ${chars:04x}, scroll {},{}, border {border}, background {back}, sprites on %{on:08b}",
            if d11 & 16 == 0 { "picture off, " } else { "" },
            if d11 & 0x20 != 0 { "bitmap" } else { "characters" },
            d16 & 7,
            d11 & 7,
        );
        let f = [("screen", screen as u64), ("graphics", chars as u64), ("d011", d11 as u64), ("d016", d16 as u64), ("d018", d18 as u64), ("sprites", on as u64), ("border", border as u64), ("background", back as u64)];
        out.push(line("vic", text, f.map(|(k, v)| (k, J::N(v))).into()));
        Ok(())
    }

    fn who(&mut self, at: Place, n: usize, out: &mut Vec<Line>) -> Result<(), String> {
        let mut c = self.rec.last_write(at, self.now)?;
        for k in 0..n {
            let Some(Change { write: Some(w), .. }) = c else {
                if k == 0 {
                    let v = self.rec.value_at(at, self.now)?;
                    let text = format!("{} = ${v:02x}: {}", self.name(Thing::Byte(at), self.now)?, self.unwritten(at));
                    out.push(line("unwritten", text, vec![("addr", J::N(at.addr as u64)), ("value", J::N(v as u64))]));
                } else {
                    out.push(line("unwritten", "   before that: ".to_string() + &self.unwritten(at), vec![("addr", J::N(at.addr as u64))]));
                }
                return Ok(());
            };
            let change = c.unwrap_or(Change { by: By::Outside, write: None, later: 0 });
            let h = self.handle(Thing::Byte(at), w.clock + 1, c);
            c = self.rec.write_before_that(at, &change)?;
            // INC, ASL ... write what they read back first: one instruction, one line
            let mut shown = change;
            let mut old = w.old;
            if let (By::Ins(i), Some(first @ Change { by: By::Ins(j), write: Some(v), .. })) = (change.by, c)
                && i.clock == j.clock
            {
                old = v.old;
                shown.write = Some(Write { old, ..w });
                c = self.rec.write_before_that(at, &first)?;
            }
            let name = self.name(Thing::Byte(at), w.clock)?;
            let mut f = vec![("ref", J::N(h as u64)), ("addr", J::N(at.addr as u64)), ("chip", J::B(at.kind == Kind::Chip))];
            f.extend(self.change_fields(&shown));
            out.push(line("write", format!("#{h} {name}: ${old:02x} -> ${:02x} by {}", w.new, self.by(&change)), f));
        }
        Ok(())
    }

    fn source_text(&mut self, s: &Source) -> Result<String, String> {
        let name = self.name(s.thing, s.before)?;
        let v = if s.thing == Thing::Reg(Reg::Carry) { s.value.to_string() } else { format!("${:02x}", s.value) };
        Ok(match s.role {
            Role::Value | Role::Carry => format!("{name} = {v}"),
            Role::Index => format!("{name} = {v} (index: which byte)"),
            Role::Pointer => format!("{name} = {v} (pointer: which byte)"),
            Role::Operand => format!("{name} = {v} (the program changed this instruction's own address)"),
        })
    }

    /// The end of the line for a source nobody has written.
    fn origin(&mut self, s: &Source, user: &Ins) -> Result<Option<String>, String> {
        let Thing::Byte(p) = s.thing else { return Ok(None) };
        if let Some(i) = self.rec.input(s)? {
            return Ok(Some(format!("read from the chip: {i}")));
        }
        if user.op().mode == "imm" && p.addr == user.pc.wrapping_add(1) && !self.rec.modified(p, user)? {
            let copied = !user.rom && self.rec.last_write(p, s.before)?.is_some();
            return Ok(Some(if copied { "in the code as it was put there" } else { "a constant in the program" }.into()));
        }
        Ok(if self.rec.last_write(p, s.before)?.is_none() { Some(self.unwritten(p)) } else { None })
    }

    fn from(&mut self, thing: Thing, before: u64, change: Option<Change>, out: &mut Vec<Line>) -> Result<(), String> {
        let chain = self.rec.chain_from(thing, before, change)?;
        let again = |n: usize| (n > 0).then(|| line("loop", format!("   ... round the same loop, {n} steps back ..."), vec![("steps", J::N(n as u64))]));
        for s in &chain.steps {
            out.extend(again(s.repeated));
            let before = s.change.write.map_or(change_clock(&s.change), |w| w.clock) + 1;
            let h = self.handle(s.thing, before, Some(s.change));
            let name = self.name(s.thing, before)?;
            let v = if s.thing == Thing::Reg(Reg::Carry) { s.value.to_string() } else { format!("${:02x}", s.value) };
            let mut f = vec![("ref", J::N(h as u64)), ("thing", J::S(name.clone())), ("value", J::N(s.value as u64))];
            f.extend(self.change_fields(&s.change));
            out.push(line("step", format!("#{h} {name} = {v}, set by {}", self.by(&s.change)), f));
            if let By::Ins(i) = s.change.by {
                for src in &s.sources {
                    let mut t = self.source_text(src)?;
                    if let Some(o) = self.origin(src, &i)? {
                        t += &format!(", {o}");
                    }
                    let f = vec![("role", J::S(format!("{:?}", src.role).to_lowercase())), ("value", J::N(src.value as u64))];
                    out.push(line("source", format!("      from {t}"), f));
                }
            }
        }
        out.extend(again(chain.repeated));
        let text = match &chain.end {
            End::Constant => "The start of it: nothing further back went in.".into(),
            End::Start => match chain.steps.last() {
                None => match thing {
                    Thing::Byte(p) => format!("{}: {}", self.name(thing, before)?, self.unwritten(p)),
                    _ => "It was so when the program started.".into(),
                },
                Some(_) => "It was so when the program started.".into(),
            },
            End::Outside => "The start of it: no instruction, but a key typed or a write of --input or --poke.".into(),
            End::Interrupt => "The start of it: an interrupt's entry puts the return address and the flags there.".into(),
            End::Own(what) => format!("The start of it: {what}."),
            End::TooLong => format!("Given up after {LONGEST} steps."),
            End::Splits(v) => format!("It splits here: {} things that vary went in. Follow one of them:", v.len()),
        };
        let kind = match chain.end {
            End::Splits(_) => "splits",
            End::TooLong => "given-up",
            _ => "end",
        };
        out.push(line(kind, text, vec![]));
        if let End::Splits(v) = &chain.end {
            for s in v {
                let t = self.source_text(s)?;
                let h = self.handle(s.thing, s.before, None);
                out.push(line("source", format!("   from #{h}   {t}"), vec![("ref", J::N(h as u64)), ("value", J::N(s.value as u64))]));
            }
        }
        Ok(())
    }

    fn pixel(&mut self, x: usize, y: usize, out: &mut Vec<Line>) -> Result<(), String> {
        let w = self.rec.pixel(self.now, x, y)?;
        let what = match w.layer {
            Layer::Border { vertical: true } => "the border above or below the picture".into(),
            Layer::Border { vertical: false } => "the border at the side".into(),
            Layer::Sprite { n, pixel } => format!("sprite {n} (pixel {pixel} of its 24 across)"),
            Layer::Graphics { mode, bits, column, lit } => format!(
                "{}, column {column}, pixel bits {bits:0width$b}, {}",
                mode_name(mode),
                if lit { "foreground" } else { "background" },
                width = if mode & 1 != 0 { 2 } else { 1 },
            ),
            Layer::Idle { .. } => "no row of characters: the byte the VIC repeats there (its idle byte)".into(),
            Layer::Empty => "background, no graphics here".into(),
        };
        let mut f = self.time_fields(w.clock);
        f.extend([("x", J::N(x as u64)), ("y", J::N(y as u64)), ("color", J::N(w.color as u64))]);
        f.push(("layer", J::S(match w.layer {
            Layer::Border { .. } => "border".into(),
            Layer::Sprite { n, .. } => format!("sprite {n}"),
            Layer::Graphics { .. } => "graphics".into(),
            Layer::Idle { .. } => "idle".into(),
            Layer::Empty => "background".into(),
        })));
        let color = COLORS[(w.color & 15) as usize];
        out.push(line("pixel", format!("pixel {x},{y} is {color} ({}): {what}   [{}]", w.color, self.when(w.clock)), f));
        if w.grey {
            out.push(line("note", "   a grey dot: the 8565 shows one when a colour register is written in that very cycle".into(), vec![]));
        }
        if !w.hidden.is_empty() {
            let v: Vec<String> = w.hidden.iter().map(u8::to_string).collect();
            out.push(line("hidden", format!("   also here, but not seen: sprite {}", v.join(", ")), vec![]));
        }
        for c in &w.causes {
            let t = Thing::Byte(c.place);
            let change = self.rec.last_write(c.place, c.before)?;
            let h = self.handle(t, c.before, change);
            let by = match &change {
                Some(ch) => format!("written by {}", self.by(ch)),
                None => self.unwritten(c.place),
            };
            let name = self.name(t, c.before)?;
            let doubt = if c.fits { "" } else { " (NOT what the VIC used: a write in that very moment, or r65 explains this one wrongly)" };
            let mut f = vec![("ref", J::N(h as u64)), ("what", J::S(c.what.into())), ("addr", J::N(c.place.addr as u64)), ("value", J::N(c.value as u64)), ("fits", J::B(c.fits)), ("checked", J::B(c.checked))];
            if let Some(ch) = &change {
                f.extend(self.change_fields(ch));
            }
            out.push(line("cause", format!("   #{h} {}: {name} = ${:02x}{doubt}, {by}", c.what, c.value), f));
        }
        Ok(())
    }
}

/// When what changed it began.
fn change_clock(c: &Change) -> u64 {
    match c.by {
        By::Ins(i) | By::Interrupt(i) | By::Transfer(i) => i.clock,
        By::Outside => c.write.map_or(0, |w| w.clock),
    }
}

fn mode_name(mode: u8) -> &'static str {
    ["text", "multicolour text", "bitmap", "multicolour bitmap", "text with four backgrounds"].get(mode as usize).unwrap_or(&"an invalid mode (black)")
}
