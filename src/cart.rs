//! What can sit in the expansion port, besides the REU (`crate::reu`): cartridges from
//! `.crt` files and memory expansions. Each is modelled after VICE's source for it: how it
//! pulls the lines /GAME and /EXROM, what it puts at $8000, $A000 and $E000, and its
//! registers at $DE00-$DFFF. There is no freeze button.
//!
//! Derived from VICE's `crt.c`, `c64cartmem.c`, `c64-generic.c`, `actionreplay.c`, `atomicpower.c`,
//! `retroreplay.c`, `easyflash.c`, `flash040core.c`, `supergames.c`, `pagefox.c`, `georam.c`,
//! `dqbb.c`, `ramcart.c`, `isepic.c` and `plus60k.c` (Andreas Boose, Marco van den Heuvel,
//! groepaz, ALeX Kazik, Hannu Nuotio, Marko Makela; GPL-2.0-or-later, see NOTICE).
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

/// How a cartridge maps the C64's memory (bit 0: /GAME pulled, bit 1: /EXROM not pulled).
const GAME_8K: u8 = 0;
const GAME_16K: u8 = 1;
const OFF: u8 = 2;
const ULTIMAX: u8 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Kind {
    /// ROM only: 8K, 16K or ultimax.
    #[default]
    Plain,
    ActionReplay,
    /// Atomic Power, also sold as Nordic Power.
    AtomicPower,
    RetroReplay,
    NordicReplay,
    EasyFlash,
    SuperGames,
    Pagefox,
    GeoRam,
    /// Double Quick Brown Box.
    Dqbb,
    RamCart,
    Isepic,
    /// 60 KB more inside the machine, switched at $D100.
    Plus60k,
}

crate::state::walk_enum!(Kind {
    Plain, ActionReplay, AtomicPower, RetroReplay, NordicReplay, EasyFlash, SuperGames, Pagefox, GeoRam, Dqbb,
    RamCart, Isepic, Plus60k,
});

use Kind::*;

#[derive(Clone, Default)]
pub struct Cart {
    kind: Kind,
    /// The mapping in the two halves of a cycle: the VIC's, then the CPU's.
    mode: [u8; 2],
    /// The ROM at $8000 and the one at $A000 or $E000, in banks of 8 KB.
    low: Vec<u8>,
    high: Vec<u8>,
    ram: Vec<u8>,
    bank: usize,
    /// The registers as written (what each means depends on the kind).
    reg: [u8; 2],
    /// Its registers still answer (some can be switched off until the next reset).
    active: bool,
    /// Its RAM is at $8000, or at $A000.
    ram_low: bool,
    ram_high: bool,
    /// Retro Replay's second register, which counts only the first time it is written.
    extended: u8,
    extended_set: bool,
    clockport: bool,
    chips: [Flash; 2],
}

crate::state::walk_fields!(Cart {
    kind, mode, low, high, ram, bank, reg, active, ram_low, ram_high, extended, extended_set, clockport, chips,
});

const ALLOW_BANK: u8 = 2;
const REU_COMPATIBLE: u8 = 0x40;

/// Cartridge RAM as VICE powers it up.
fn power_up(size: usize) -> Vec<u8> {
    (0..size).map(|i| if ((i + 1) >> 1 ^ i >> 8) & 1 != 0 { 0 } else { 0xff }).collect()
}

impl Cart {
    /// A cartridge from the bytes of a `.crt` file.
    pub fn from_crt(file: &[u8]) -> Result<Cart, String> {
        let long = |a: usize| u32::from_be_bytes(std::array::from_fn(|i| file[a + i])) as usize;
        let word = |a: usize| u16::from_be_bytes([file[a], file[a + 1]]);
        if file.len() < 0x40 || !file.starts_with(b"C64 CARTRIDGE   ") {
            return Err("not a C64 cartridge file (.crt)".into());
        }
        let (number, revision) = (word(0x16), file[0x1a]);
        let (kind, banks) = match number {
            0 => (Plain, 1),
            1 => (ActionReplay, 4),
            8 => (SuperGames, 4),
            9 => (AtomicPower, 4),
            32 => (EasyFlash, 64),
            // (banks 8-15 lie in the half of the flash that only the bank jumper shows; it is
            // open here, as in VICE unless told otherwise)
            36 => (if revision > 0 { NordicReplay } else { RetroReplay }, 16),
            53 => (Pagefox, 4),
            n => {
                return Err(format!(
                    "cartridge type {n} is not supported (plain 8K, 16K and ultimax, Action Replay, Super Games, \
                     Atomic Power, EasyFlash, Retro Replay and Pagefox are)"
                ));
            }
        };
        let both = matches!(kind, Plain | EasyFlash | SuperGames | Pagefox);
        let mut c = Cart { kind, low: vec![0xff; banks << 13], ..Default::default() };
        if both {
            c.high = vec![0xff; banks << 13];
        }
        let (mut at, mut chips, mut top) = (long(0x10).max(0x40), 0, 0);
        while at.checked_add(16).is_some_and(|end| end <= file.len()) && file[at..].starts_with(b"CHIP") {
            let (skip, bank, start, size) = (long(at + 4), word(at + 10) as usize, word(at + 12), word(at + 14) as usize);
            let data = at
                .checked_add(16 + size)
                .and_then(|end| file.get(at + 16..end))
                .ok_or_else(|| format!("cartridge chip {chips} is cut off"))?;
            let fits = match kind {
                Plain => matches!((start, size), (0x8000, 1..=0x4000) | (0xe000, 0x2000) | (0xf000, 0x1000)),
                EasyFlash => matches!((start, size), (0x8000, 0x2000 | 0x4000) | (0xa000 | 0xe000, 0x2000)),
                SuperGames | Pagefox => (start, size) == (0x8000, 0x4000),
                _ => size == 0x2000,
            };
            if !fits || bank >= banks {
                return Err(format!("cartridge chip {chips}: {size} bytes at ${start:04x} in bank {bank} do not fit its type"));
            }
            for (i, &b) in data.iter().enumerate() {
                let a = start as usize + i;
                let rom = if both && a & 0x2000 != 0 { &mut c.high } else { &mut c.low };
                rom[bank << 13 | a & 0x1fff] = b;
            }
            top = top.max(start as usize + size);
            chips += 1;
            at = at.saturating_add(skip.max(16 + size));
        }
        // (a chip whose bytes are all there may promise more in its packet length, as in VICE)
        let rest = file.get(at..).unwrap_or(&[]);
        if chips > 0 && !rest.is_empty() && rest.len() < 16 && rest.iter().zip(b"CHIP").all(|(a, b)| a == b) {
            return Err(format!("cartridge chip {chips} is cut off"));
        }
        if chips == 0 {
            return Err("a cartridge file without a chip".into());
        }
        if kind == Plain {
            c.reg[0] = if top > 0xc000 { ULTIMAX } else if top > 0xa000 { GAME_16K } else { GAME_8K };
        }
        if kind == EasyFlash && c.high[0x1800..].starts_with(b"eapi") {
            // The driver for these chips, as the program that writes a real one does.
            c.high[0x1800..0x1b00].copy_from_slice(&crate::eapi::AM29F040);
        }
        c.ram = power_up(match kind {
            ActionReplay | AtomicPower => 0x2000,
            RetroReplay | NordicReplay | Pagefox => 0x8000,
            EasyFlash => 0x100,
            _ => 0,
        });
        c.reset();
        Ok(c)
    }

    /// A memory expansion by name: `georam` (512 KB), `dqbb` (256 KB), `ramcart` (128 KB),
    /// `isepic` (2 KB) or `plus60k`.
    pub fn expansion(name: &str) -> Result<Cart, String> {
        let (kind, kb) = match name {
            "georam" => (GeoRam, 512),
            "dqbb" => (Dqbb, 256),
            "ramcart" => (RamCart, 128),
            "isepic" => (Isepic, 2),
            "plus60k" => (Plus60k, 64),
            _ => return Err(format!("no memory expansion {name} (georam, dqbb, ramcart, isepic or plus60k)")),
        };
        let mut c = Cart { kind, ram: power_up(kb << 10), ..Default::default() };
        c.reset();
        Ok(c)
    }

    /// The reset line.
    pub(crate) fn reset(&mut self) {
        self.active = true;
        (self.bank, self.ram_low, self.ram_high) = (0, false, false);
        (self.extended, self.extended_set, self.clockport) = (0, false, false);
        let mode = match self.kind {
            Plain => self.reg[0],
            EasyFlash => ULTIMAX,
            SuperGames | Pagefox => GAME_16K,
            GeoRam | Isepic | Plus60k => OFF,
            _ => GAME_8K,
        };
        self.mode = [mode; 2];
        if self.kind != Plain {
            self.reg = [0; 2];
        }
        self.chips = Default::default();
    }

    /// The cartridge port's lines as they map the CPU's memory: whether /GAME and /EXROM
    /// are pulled.
    pub(crate) fn lines(&self) -> (bool, bool) {
        (self.mode[1] & 1 != 0, self.mode[1] & 2 == 0)
    }

    /// The VIC sees the cartridge, in the first (0) or second (1) half of a cycle.
    pub(crate) fn ultimax(&self, half: usize) -> bool {
        self.mode[half] == ULTIMAX
    }

    /// The machine's RAM from $1000 up is the expansion's business.
    pub(crate) fn takes_ram(&self) -> bool {
        self.kind == Plus60k
    }

    fn rom(rom: &[u8], bank: usize, a: usize) -> u8 {
        rom[(bank << 13 | a) & (rom.len() - 1)]
    }

    /// Where the Retro Replay's RAM is mapped at $A000 or in the I/O area.
    fn rr_ram(&self, a: usize) -> usize {
        if self.extended & ALLOW_BANK != 0 { (self.bank & 3) << 13 | a } else { a }
    }

    /// What it has at `addr` ($1000-$FFFF, where it is mapped), `under` being the C64's own
    /// RAM there. None: nothing drives the bus. Without side effects.
    pub(crate) fn peek(&self, addr: u16, under: u8) -> Option<u8> {
        let a = addr as usize & 0x1fff;
        let b = self.bank;
        if self.kind == Plus60k {
            return Some(if self.reg[0] != 0 { self.ram[addr as usize] } else { under });
        }
        match addr >> 13 {
            4 => match self.kind {
                // chip and RAM both on the bus
                ActionReplay if self.reg[0] & 0x23 == 0x22 => Some(under | self.ram[a]),
                ActionReplay | AtomicPower if self.ram_low => Some(self.ram[a]),
                RetroReplay | NordicReplay if self.ram_low => Some(self.ram[(b & 3) << 13 | a]),
                RetroReplay | NordicReplay if self.mode[1] == GAME_16K && !self.ram_high => None,
                Pagefox if b >> 1 == 2 => Some(self.ram[(b & 1) << 14 | a]),
                Dqbb => Some(self.ram[b << 14 | a]),
                RamCart => Some(under),
                _ => Some(Self::rom(&self.low, b, a)),
            },
            5 if self.ultimax(1) => None,
            5 | 7 => self.peek_high(a),
            _ => None,
        }
    }

    /// The upper chip select, /ROMH: also what the VIC reads at $3000-$3FFF in ultimax mode.
    pub(crate) fn peek_high(&self, a: usize) -> Option<u8> {
        let b = self.bank;
        Some(match self.kind {
            AtomicPower if self.ram_high => self.ram[a],
            NordicReplay if self.ram_high => self.ram[self.rr_ram(a)],
            RetroReplay | NordicReplay if self.extended & ALLOW_BANK == 0 && self.ram_low => Self::rom(&self.low, b & !3, a),
            ActionReplay | AtomicPower | RetroReplay | NordicReplay => Self::rom(&self.low, b, a),
            Pagefox if b >> 1 == 2 => self.ram[(b & 1) << 14 | 0x2000 | a],
            Dqbb => self.ram[b << 14 | 0x2000 | a],
            Plain | EasyFlash | SuperGames | Pagefox => Self::rom(&self.high, b, a),
            _ => return None,
        })
    }

    pub(crate) fn bytes(&self) -> usize {
        self.low.len() + self.high.len() + self.ram.len()
    }

    /// The CPU reads `addr`: as `peek`, but a flash chip that is busy answers for itself.
    pub(crate) fn read(&mut self, addr: u16, under: u8, clock: u64) -> Option<u8> {
        let v = self.peek(addr, under);
        if self.kind == EasyFlash && v.is_some() {
            let half = (addr >> 13 != 4) as usize;
            let rom = if half == 0 { &mut self.low } else { &mut self.high };
            return Some(self.chips[half].read(rom, self.bank << 13 | addr as usize & 0x1fff, clock));
        }
        v
    }

    /// The CPU writes to memory at `addr` ($1000-$FFFF, no I/O); `mapped`: the cartridge is
    /// what it would read there. Returns whether the C64's RAM gets the byte too.
    pub(crate) fn write(&mut self, addr: u16, v: u8, mapped: bool, clock: u64) -> bool {
        let a = addr as usize & 0x1fff;
        let b = self.bank;
        let ultimax = self.ultimax(1);
        match (self.kind, addr >> 13) {
            (Plus60k, _) => {
                if self.reg[0] != 0 {
                    self.ram[addr as usize] = v;
                }
                return self.reg[0] == 0;
            }
            (ActionReplay | AtomicPower, 4) if self.ram_low => self.ram[a] = v,
            (RetroReplay | NordicReplay, 4) if self.ram_low && (ultimax || self.kind == NordicReplay) => {
                self.ram[(b & 3) << 13 | a] = v;
            }
            (AtomicPower, 5) if self.ram_high && mapped && !ultimax => {
                self.ram[a] = v;
                return false;
            }
            (NordicReplay, 5) if self.ram_high && mapped && !ultimax => {
                let at = self.rr_ram(a);
                self.ram[at] = v;
                return false;
            }
            (Pagefox, 4 | 5) if b >> 1 == 2 => self.ram[(b & 1) << 14 | addr as usize & 0x3fff] = v,
            (Dqbb, 4 | 5 | 7) if mapped && self.reg[0] & 0x10 != 0 && !(ultimax && addr >> 13 == 5) => {
                self.ram[b << 14 | addr as usize & 0x3fff] = v;
            }
            (EasyFlash, half @ (4 | 7)) if ultimax => {
                let half = (half == 7) as usize;
                let rom = if half == 0 { &mut self.low } else { &mut self.high };
                self.chips[half].write(rom, b << 13 | a, v, clock);
            }
            _ => {}
        }
        !ultimax
    }

    /// The CPU reads $DE00-$DFFF; `open` is what the VIC left on the bus. None: that is
    /// what the CPU gets.
    pub(crate) fn io_read(&mut self, addr: u16, open: u8) -> Option<u8> {
        if self.active && addr < 0xdf00 {
            match self.kind {
                // these take a read for a write of whatever is on the bus
                ActionReplay | AtomicPower => self.io_write(addr, open),
                Isepic => self.io_write(addr, 0),
                RamCart if addr & 0xff == 1 => return Some(open & 0x7e | self.reg[1]),
                _ => {}
            }
        }
        self.io_peek(addr)
    }

    /// As `io_read`, without side effects.
    pub(crate) fn io_peek(&self, addr: u16) -> Option<u8> {
        let a = addr as usize & 0xff;
        let b = self.bank;
        let second = addr >= 0xdf00;
        match self.kind {
            ActionReplay | AtomicPower if self.active && second => Some(if self.ram_low || self.ram_high {
                self.ram[0x1f00 | a]
            } else {
                Self::rom(&self.low, b, 0x1f00 | a)
            }),
            RetroReplay | NordicReplay if self.active => {
                if !second && a < 2 {
                    return Some(((b & 3) << 3 | (b & 4) << 5) as u8 | self.extended & (ALLOW_BANK | REU_COMPATIBLE));
                }
                if !second && self.clockport && a < 0x10 || second == (self.extended & REU_COMPATIBLE != 0) {
                    return None;
                }
                let at = addr as usize & 0x1fff;
                if self.ram_low || self.ram_high {
                    Some(self.ram[self.rr_ram(at)])
                } else if self.mode[1] == ULTIMAX || self.mode[1] == GAME_16K {
                    None
                } else {
                    Some(Self::rom(&self.low, b, at))
                }
            }
            EasyFlash if second => Some(self.ram[a]),
            GeoRam if !second => Some(self.ram[self.window() | a]),
            RamCart if second => Some(self.ram[self.window() | a]),
            RamCart => Some(if a < 2 { self.reg[a] } else { 0 }),
            Isepic if second => Some(self.ram[b << 8 | a]),
            _ => None,
        }
    }

    /// Can it answer a read of $DF00-$DFFF (`io_peek`)?
    pub(crate) fn answers_df00(&self) -> bool {
        matches!(self.kind, ActionReplay | AtomicPower | RetroReplay | NordicReplay | EasyFlash | RamCart | Isepic)
    }

    /// The page of its RAM that a RAM disk shows in the I/O area.
    fn window(&self) -> usize {
        let r = self.reg.map(usize::from);
        if self.kind == GeoRam { (r[1] & 31) << 14 | (r[0] & 63) << 8 } else { (r[1] & 1) << 16 | r[0] << 8 }
    }

    /// The CPU writes to $DE00-$DFFF.
    pub(crate) fn io_write(&mut self, addr: u16, v: u8) {
        let a = addr as usize & 0xff;
        let second = addr >= 0xdf00;
        match self.kind {
            ActionReplay | AtomicPower if self.active && second => {
                if self.ram_low || self.ram_high {
                    self.ram[0x1f00 | a] = v;
                }
            }
            ActionReplay if self.active => {
                self.reg[0] = v;
                self.active = v & 4 == 0;
                self.ram_low = v & 0x20 != 0;
                self.bank = (v >> 3 & 3) as usize;
                self.mode = [if v & 0x23 == 0x22 { GAME_8K } else { v & 3 }; 2];
            }
            AtomicPower if self.active => {
                self.active = v & 4 == 0;
                self.ram_high = v & 0xe7 == 0x22;
                self.ram_low = !self.ram_high && v & 0x20 != 0;
                self.bank = (v >> 3 & 3) as usize;
                self.mode = [OFF, if self.ram_high { GAME_16K } else { v & 3 }];
            }
            RetroReplay | NordicReplay if self.active => self.rr_write(addr, v),
            EasyFlash if second => self.ram[a] = v,
            EasyFlash if a & 2 == 0 => self.bank = (v & 0x3f) as usize,
            EasyFlash => {
                self.reg[1] = v & 0x87;
                self.mode = [[ULTIMAX, ULTIMAX, GAME_16K, GAME_16K, OFF, ULTIMAX, GAME_8K, GAME_16K][(v & 7) as usize]; 2];
            }
            SuperGames if second && self.active => {
                self.active = v & 8 == 0;
                self.bank = (v & 3) as usize;
                self.mode = [if v & 4 == 0 { GAME_16K } else { OFF }; 2];
            }
            Pagefox if !second && a >= 0x80 => {
                self.bank = (v >> 1 & 7) as usize; // bits 2-3 pick the chip (2: the RAM), bit 1 its half
                self.mode = [if v & 0x10 == 0 { GAME_16K } else { OFF }; 2];
            }
            GeoRam if second => self.reg[a & 1] = v,
            GeoRam => {
                let at = self.window() | a;
                self.ram[at] = v;
            }
            Dqbb if !second => {
                self.reg[0] = v;
                self.bank = (v & 3 | v >> 1 & 4 | v >> 2 & 8) as usize;
                self.mode = [match v & 0x84 {
                    0 => GAME_8K,
                    4 => GAME_16K,
                    _ => OFF,
                }; 2];
            }
            RamCart if second => {
                let at = self.window() | a;
                self.ram[at] = v;
            }
            RamCart if a == 0 => self.reg[0] = v,
            RamCart if a == 1 => self.reg[1] = v & 0x81,
            Isepic if second => self.ram[self.bank << 8 | a] = v,
            Isepic => self.bank = a >> 2 & 1 | a & 2 | (a & 1) << 2,
            _ => {}
        }
    }

    fn rr_write(&mut self, addr: u16, v: u8) {
        let bank = (v >> 3 & 3 | v >> 5 & 4) as usize;
        match addr {
            0xde00 => {
                let both = v & 0x67 == 0x22;
                self.bank = bank;
                self.ram_high = both;
                self.ram_low = v & 0x20 != 0 && !(both && self.kind == NordicReplay);
                let mode = match (both, self.kind) {
                    (false, _) => v & 3,
                    (true, NordicReplay) => GAME_16K,
                    (true, _) => OFF,
                };
                self.mode = [GAME_8K, mode];
                self.active = v & 4 == 0;
            }
            0xde01 => {
                if !self.extended_set {
                    self.extended = v & (ALLOW_BANK | REU_COMPATIBLE);
                    self.extended_set = true;
                }
                self.bank = bank;
                self.clockport = v & 1 != 0;
            }
            _ => {
                let second = addr >= 0xdf00;
                if !second && self.clockport && addr < 0xde10 || second == (self.extended & REU_COMPATIBLE != 0) {
                    return;
                }
                if self.ram_low || self.ram_high && self.kind == NordicReplay {
                    let at = self.rr_ram(addr as usize & 0x1fff);
                    self.ram[at] = v;
                }
            }
        }
    }

    /// $D100-$D1FF: the switch of the 60 KB expansion.
    pub(crate) fn d100_write(&mut self, v: u8) {
        self.reg[0] = v & 0x80;
    }
}

// ---------------------------------------------------------------- flash memory

/// Where the command sequence of an Am29F040B stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Step {
    #[default]
    Read,
    /// It tells what chip it is.
    Identify,
    Unlock1,
    Unlock2,
    Program,
    ProgramFailed,
    Erase,
    EraseUnlock1,
    EraseUnlock2,
    /// More sectors may be named before it begins.
    EraseWaits,
    ErasesSectors,
    Suspended,
    ErasesChip,
}

crate::state::walk_enum!(Step {
    Read, Identify, Unlock1, Unlock2, Program, ProgramFailed, Erase, EraseUnlock1, EraseUnlock2, EraseWaits,
    ErasesSectors, Suspended, ErasesChip,
});

const SECTOR: usize = 0x10000;
const SECTOR_WAIT: u64 = 50;
const SECTOR_TIME: u64 = 1_000_000;
const CHIP_TIME: u64 = 8_000_000;

/// One of the EasyFlash's two chips: 512 KB in eight sectors.
#[derive(Clone, Copy, Default)]
struct Flash {
    step: Step,
    /// Read or Identify: where it goes back to after a command.
    base: Step,
    status: u8,
    /// Sectors to erase, one bit each.
    sectors: u8,
    /// When the erase takes its next step.
    due: u64,
}

crate::state::walk_fields!(Flash { step, base, status, sectors, due });

impl Flash {
    fn catch_up(&mut self, rom: &mut [u8], clock: u64) {
        while matches!(self.step, Step::EraseWaits | Step::ErasesSectors | Step::ErasesChip) && self.due <= clock {
            match self.step {
                Step::EraseWaits => {
                    self.step = Step::ErasesSectors;
                    self.due += SECTOR_TIME;
                }
                Step::ErasesSectors => {
                    let s = self.sectors.trailing_zeros() as usize;
                    rom[s * SECTOR..][..SECTOR].fill(0xff);
                    self.sectors &= self.sectors - 1;
                    if self.sectors == 0 {
                        self.step = self.base;
                    }
                    self.due += SECTOR_TIME;
                }
                _ => {
                    rom.fill(0xff);
                    self.step = self.base;
                }
            }
        }
    }

    fn read(&mut self, rom: &mut [u8], a: usize, clock: u64) -> u8 {
        self.catch_up(rom, clock);
        match self.step {
            Step::Identify => match a & 0xff {
                0 => 0x01, // AMD
                1 => 0xa4, // Am29F040B
                2 => 0,    // not write-protected
                _ => rom[a],
            },
            Step::ProgramFailed => !self.status & 0x80 | ((clock & 2) << 5) as u8 | 0x20,
            Step::EraseWaits | Step::ErasesSectors | Step::ErasesChip | Step::Suspended => {
                let v = self.status;
                self.status ^= 0x40;
                if self.step == Step::EraseWaits { v } else { v | 8 }
            }
            _ => rom[a],
        }
    }

    fn write(&mut self, rom: &mut [u8], a: usize, v: u8, clock: u64) {
        self.catch_up(rom, clock);
        let first = a & 0x7ff == 0x555;
        let second = a & 0x7ff == 0x2aa;
        let step = |ok: bool, next: Step, base: Step| if ok { next } else { base };
        self.step = match self.step {
            Step::Read => step(first && v == 0xaa, Step::Unlock1, Step::Read),
            Step::Identify | Step::ProgramFailed => {
                if v == 0xf0 {
                    self.base = Step::Read;
                    Step::Read
                } else {
                    step(first && v == 0xaa, Step::Unlock1, self.step)
                }
            }
            Step::Unlock1 => step(second && v == 0x55, Step::Unlock2, self.base),
            Step::Unlock2 => match v {
                0x90 | 0xf0 if first => {
                    self.base = if v == 0x90 { Step::Identify } else { Step::Read };
                    self.base
                }
                0xa0 if first => Step::Program,
                0x80 if first => Step::Erase,
                _ => self.base,
            },
            Step::Program => {
                rom[a] &= v;
                self.status = v;
                step(rom[a] == v, self.base, Step::ProgramFailed)
            }
            Step::Erase => step(first && v == 0xaa, Step::EraseUnlock1, self.base),
            Step::EraseUnlock1 => step(second && v == 0x55, Step::EraseUnlock2, self.base),
            Step::EraseUnlock2 if first && v == 0x10 => {
                self.status = 0;
                self.due = clock + CHIP_TIME;
                Step::ErasesChip
            }
            Step::EraseUnlock2 if v == 0x30 => {
                self.status = 0;
                self.sectors |= 1 << (a / SECTOR);
                self.due = clock + SECTOR_WAIT;
                Step::EraseWaits
            }
            Step::EraseUnlock2 => self.base,
            Step::EraseWaits if v == 0x30 => {
                self.sectors |= 1 << (a / SECTOR);
                Step::EraseWaits
            }
            Step::EraseWaits => {
                self.sectors = 0;
                self.base
            }
            Step::ErasesSectors if v == 0xb0 => Step::Suspended,
            Step::Suspended if v == 0x30 => {
                self.due = clock + SECTOR_TIME;
                Step::ErasesSectors
            }
            busy => busy,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: usize = 0x40;

    fn crt(number: u16, revision: u8, chips: &[(u16, u16, Vec<u8>)]) -> Vec<u8> {
        let mut f = b"C64 CARTRIDGE   \0\0\0\x40\x01\0".to_vec();
        f.extend(number.to_be_bytes());
        f.extend([0, 0, revision]);
        f.resize(HEADER, 0);
        for (bank, start, data) in chips {
            f.extend(b"CHIP");
            f.extend((data.len() as u32 + 16).to_be_bytes());
            f.extend([0, 0]);
            f.extend([*bank, *start, data.len() as u16].map(u16::to_be_bytes).concat());
            f.extend(data);
        }
        f
    }

    /// 8 KB chips, each filled with the number of its bank (at $A000: plus $80).
    fn banks(number: u16, n: u16, both: bool) -> Cart {
        let chips: Vec<_> = (0..n)
            .flat_map(|b| {
                let mut c = vec![(b, 0x8000, vec![b as u8; 0x2000])];
                if both {
                    c.push((b, 0xa000, vec![b as u8 | 0x80; 0x2000]));
                }
                c
            })
            .collect();
        Cart::from_crt(&crt(number, 0, &chips)).unwrap()
    }

    #[test]
    fn a_plain_cartridge_maps_what_its_chips_need() {
        let c = |start, size| Cart::from_crt(&crt(0, 0, &[(0, start, (0..size).map(|i: usize| (i >> 8) as u8).collect())])).unwrap();
        let c8 = c(0x8000, 0x2000);
        assert_eq!((c8.mode[0], c8.lines()), (GAME_8K, (false, true)));
        assert_eq!((c8.peek(0x8000, 9), c8.peek(0x9fff, 9)), (Some(0), Some(0x1f)));
        let c16 = c(0x8000, 0x4000);
        assert_eq!((c16.mode[0], c16.lines()), (GAME_16K, (true, true)));
        assert_eq!((c16.peek(0x9000, 9), c16.peek(0xa000, 9), c16.peek(0xbf00, 9)), (Some(0x10), Some(0x20), Some(0x3f)));
        let max = c(0xe000, 0x2000);
        assert_eq!((max.mode[0], max.lines()), (ULTIMAX, (true, false)));
        assert_eq!((max.peek(0xff00, 9), max.peek(0xa000, 9), max.peek(0xc000, 9)), (Some(0x1f), None, None));
        assert!(max.ultimax(0) && max.ultimax(1));
    }

    #[test]
    fn a_damaged_crt_is_refused() {
        let good = crt(0, 0, &[(0, 0x8000, vec![1; 0x2000])]);
        for len in (0..200).chain(good.len() - 200..good.len()) {
            assert!(Cart::from_crt(&good[..len]).is_err(), "{len} bytes of it");
        }
        // behind a whole chip: the beginning of another; and what is no chip at all
        for n in 1..16 {
            let two = crt(32, 0, &[(0, 0x8000, vec![1; 0x2000]), (1, 0x8000, vec![1; 0x2000])]);
            assert!(Cart::from_crt(&two[..good.len() + n]).err().unwrap().contains("chip 1 is cut off"), "{n}");
            assert!(Cart::from_crt(&[&good[..], &vec![0; n]].concat()).is_ok());
        }
        for (number, chip, says) in [
            (0, (0, 0x9000, vec![0; 0x2000]), "do not fit"),
            (0, (1, 0x8000, vec![0; 0x2000]), "do not fit"),
            (32, (64, 0x8000, vec![0; 0x2000]), "do not fit"),
            (32, (0, 0x8000, vec![0; 0x1000]), "do not fit"),
            (5, (0, 0x8000, vec![0; 0x2000]), "type 5 is not supported"),
        ] {
            assert!(Cart::from_crt(&crt(number, 0, &[chip])).err().unwrap().contains(says));
        }
        let mut far = good.clone();
        far[0x10..0x14].fill(0xff); // the first chip beyond the end of the file
        assert!(Cart::from_crt(&far).err().unwrap().contains("without a chip"));
        assert!(Cart::expansion("georam2").is_err());
    }

    #[test]
    fn an_action_replay_switches_banks_and_its_ram_until_it_is_off() {
        let mut c = banks(1, 4, false);
        assert_eq!(c.peek(0x8000, 9), Some(0));
        c.io_write(0xde00, 0x10);
        assert_eq!((c.peek(0x8000, 9), c.io_peek(0xdf12)), (Some(2), Some(2)));
        c.io_write(0xde00, 0x20); // RAM at $8000 and $DF00, 8K
        c.write(0x9f12, 0x77, true, 0);
        assert_eq!((c.peek(0x9f12, 9), c.io_peek(0xdf12)), (Some(0x77), Some(0x77)));
        c.io_write(0xdf13, 0x78);
        assert_eq!(c.peek(0x9f13, 9), Some(0x78));
        c.io_write(0xde00, 0x06); // off, and nothing brings it back but a reset
        c.io_write(0xde00, 0x08);
        assert_eq!((c.mode[0], c.io_peek(0xdf12)), (OFF, None));
        c.reset();
        assert_eq!((c.mode[0], c.peek(0x8000, 9)), (GAME_8K, Some(0)));
    }

    #[test]
    fn an_easyflash_switches_banks_and_modes() {
        let mut c = banks(32, 64, true);
        assert_eq!(c.mode[0], ULTIMAX);
        c.io_write(0xde02, 0x07);
        c.io_write(0xde00, 41);
        assert_eq!((c.mode[0], c.peek(0x8123, 9), c.peek(0xa123, 9)), (GAME_16K, Some(41), Some(0x80 | 41)));
        c.io_write(0xde02, 0x06);
        assert_eq!(c.mode[0], GAME_8K);
        c.io_write(0xde02, 0x04);
        assert_eq!(c.mode[0], OFF);
        c.io_write(0xdf80, 0x5a);
        assert_eq!(c.io_peek(0xdf80), Some(0x5a));
    }

    #[test]
    fn an_easyflash_programs_and_erases_its_flash() {
        let mut c = banks(32, 64, true);
        c.io_write(0xde00, 9);
        let command = |c: &mut Cart, v: u8, now: u64| {
            for (a, v) in [(0x8555, 0xaa), (0x82aa, 0x55), (0x8555, v)] {
                assert!(!c.write(a, v, true, now), "the RAM under it does not get it in ultimax mode");
            }
        };
        c.write(0x8000, 0, true, 0);
        assert_eq!(c.read(0x8000, 0, 0), Some(9), "no command, no change");
        command(&mut c, 0x90, 0);
        assert_eq!((c.read(0x8000, 0, 0), c.read(0x8001, 0, 0)), (Some(0x01), Some(0xa4)), "Am29F040B");
        assert_eq!(c.read(0xe000, 0, 0), Some(0x89), "the other chip has heard nothing");
        c.write(0x8000, 0xf0, true, 0);
        command(&mut c, 0xa0, 0);
        c.write(0x8000, 0x08, true, 0);
        assert_eq!((c.read(0x8000, 0, 0), c.read(0x8001, 0, 0)), (Some(8), Some(9)), "a bit can be cleared");
        command(&mut c, 0xa0, 0);
        c.write(0x8000, 0x18, true, 0);
        let (a, b) = (c.read(0x8000, 0, 0).unwrap(), c.read(0x8000, 0, 2).unwrap());
        assert_eq!((a & 0x20, a ^ b), (0x20, 0x40), "but not set: it says that it failed");
        c.write(0x8000, 0xf0, true, 0);
        assert_eq!(c.read(0x8000, 0, 0), Some(8));
        // erase the sector of banks 8-15
        command(&mut c, 0x80, 1000);
        c.write(0x8555, 0xaa, true, 1000);
        c.write(0x82aa, 0x55, true, 1000);
        c.write(0x8000, 0x30, true, 1000);
        let done = 1000 + SECTOR_WAIT + SECTOR_TIME;
        let (a, b) = (c.read(0x8000, 0, done - 1).unwrap(), c.read(0x8000, 0, done - 1).unwrap());
        assert_eq!((a & 0x80, a ^ b), (0, 0x40), "busy: bit 6 toggles");
        assert_eq!(c.read(0x8000, 0, done), Some(0xff));
        for (bank, v) in [(7, 7), (8, 0xff), (15, 0xff), (16, 16)] {
            c.io_write(0xde00, bank);
            assert_eq!((c.read(0x9fff, 0, done), c.read(0xffff, 0, done)), (Some(v), Some(0x80 | bank)), "bank {bank}");
        }
    }

    #[test]
    fn the_driver_for_these_chips_is_put_into_an_easyflash() {
        let mut high = vec![0; 0x2000];
        high[0x1800..0x1804].copy_from_slice(b"eapi");
        let c = Cart::from_crt(&crt(32, 0, &[(0, 0xa000, high.clone())])).unwrap();
        assert_eq!(c.high[0x1800..0x1b00], crate::eapi::AM29F040);
        assert_eq!((c.high[0x17ff], c.high[0x1b00]), (0, 0));
        high[0x1800] = 0;
        let c = Cart::from_crt(&crt(32, 0, &[(0, 0xa000, high)])).unwrap();
        assert_eq!(c.high[0x1802], b'p', "only where a driver belongs");
        assert_eq!(c.high[0x1804], 0);
    }

    #[test]
    fn super_games_and_the_retro_replay_switch_off() {
        let chips: Vec<_> = (0..4).map(|b| (b, 0x8000, vec![b as u8 + 1; 0x4000])).collect();
        let mut c = Cart::from_crt(&crt(8, 0, &chips)).unwrap();
        c.io_write(0xdf00, 2);
        assert_eq!((c.peek(0x8000, 9), c.peek(0xbfff, 9), c.mode[0]), (Some(3), Some(3), GAME_16K));
        c.io_write(0xdf00, 0x0c);
        c.io_write(0xdf00, 1);
        assert_eq!(c.mode[0], OFF);

        let mut c = banks(36, 8, false);
        c.io_write(0xde00, 0x98); // bank 7: bits 3, 4 and 7
        assert_eq!((c.peek(0x8000, 9), c.io_peek(0xde00)), (Some(7), Some(0x98)));
        c.io_write(0xde00, 0x06);
        c.io_write(0xde00, 0x00);
        assert_eq!((c.mode[1], c.io_peek(0xde00)), (OFF, None));
    }

    #[test]
    fn each_memory_expansion_keeps_its_bytes_apart() {
        // GeoRAM: a page at $DE00, chosen at $DFFE (page) and $DFFF (16 KB block)
        let mut c = Cart::expansion("georam").unwrap();
        for i in 0..2048u32 {
            c.io_write(0xdffe, i as u8 & 63);
            c.io_write(0xdfff, (i >> 6) as u8);
            c.io_write(0xde00 | i as u16 & 0xff, (i * 7 + (i >> 8)) as u8);
        }
        for i in 0..2048u32 {
            c.io_write(0xdffe, i as u8 & 63);
            c.io_write(0xdfff, (i >> 6) as u8);
            assert_eq!(c.io_peek(0xde00 | i as u16 & 0xff), Some((i * 7 + (i >> 8)) as u8));
        }
        // RamCart: a page at $DF00, chosen at $DE00 and $DE01 (bit 0)
        let mut c = Cart::expansion("ramcart").unwrap();
        for (page, high, v) in [(3, 0, 1), (3, 1, 2), (4, 0, 3)] {
            c.io_write(0xde00, page);
            c.io_write(0xde01, high);
            c.io_write(0xdf55, v);
        }
        c.io_write(0xde00, 3);
        assert_eq!(c.io_peek(0xdf55), Some(1));
        c.io_write(0xde01, 1);
        assert_eq!(c.io_peek(0xdf55), Some(2));
        // Double Quick Brown Box: 16 KB blocks, written only with bit 4
        let mut c = Cart::expansion("dqbb").unwrap();
        c.io_write(0xde00, 0x15);
        assert_eq!(c.mode[0], GAME_16K);
        c.write(0x8001, 0x11, true, 0);
        c.write(0xa001, 0x22, true, 0);
        c.io_write(0xde00, 0x05);
        c.write(0x8001, 0x33, true, 0);
        assert_eq!((c.peek(0x8001, 9), c.peek(0xa001, 9)), (Some(0x11), Some(0x22)));
        c.io_write(0xde00, 0x80);
        assert_eq!(c.mode[0], OFF);
        // ISEPIC: any access to $DE00-$DE07 picks one of eight pages at $DF00
        let mut c = Cart::expansion("isepic").unwrap();
        for i in 0..8 {
            c.io_write(0xde00 + i, 0);
            c.io_write(0xdf42, i as u8 + 1);
        }
        for i in 0..8 {
            c.io_read(0xde00 + i, 0);
            assert_eq!(c.io_peek(0xdf42), Some(i as u8 + 1));
        }
        // 60 KB more, instead of the C64's own from $1000 up
        let mut c = Cart::expansion("plus60k").unwrap();
        assert!(c.takes_ram() && c.write(0x4000, 5, false, 0), "the C64's RAM");
        c.d100_write(0x80);
        assert!(!c.write(0x4000, 6, false, 0));
        assert_eq!(c.peek(0x4000, 5), Some(6));
        c.d100_write(0);
        assert_eq!(c.peek(0x4000, 5), Some(5));
    }
}
