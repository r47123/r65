//! Commodore's RAM Expansion Unit (1700, 1764, 1750 and the larger ones built since): its
//! registers at $DF00-$DF0A and the transfers its controller makes while it holds the CPU.
//! After VICE's `reu.c`, cycle for cycle as x64sc has them.
//!
//! Derived from VICE's `reu.c` (Wolfgang Moser, Jouko Valta, Richard Hable, Ettore Perazzoli;
//! GPL-2.0-or-later, see NOTICE).
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

use crate::c64::C64Bus;

const AUTOLOAD: u8 = 0x20;
const NO_FF00: u8 = 0x10;
const EXECUTE: u8 = 0x80;
const PENDING: u8 = 0x80;
const END_OF_BLOCK: u8 = 0x40;
const VERIFY_ERROR: u8 = 0x20;

/// The four registers a transfer counts, and their copies that autoload brings back.
#[derive(Clone, Copy, Default)]
struct Counters {
    host: u16,
    reu: u16,
    bank: u8,
    len: u16,
}

crate::state::walk_fields!(Counters { host, reu, bank, len });

#[derive(Clone, Default)]
pub struct Reu {
    ram: Vec<u8>,
    status: u8,
    command: u8,
    now: Counters,
    /// What was written last: a write to one half of a register takes the other from here.
    written: Counters,
    int_mask: u8,
    control: u8,
    /// The last byte on the unit's own bus: what a read returns where it has no RAM.
    bus: u8,
    pub(crate) irq: bool,
    /// Where the controller's 19-bit address starts again (128 KB on the 1700).
    wrap: u32,
    /// Address bits that reach the RAM.
    ram_mask: u32,
    /// Address bits that come back into the registers after a transfer.
    kept: u32,
    /// Bank bits the unit does not have.
    no_bank: u8,
    big_chips: u8,
}

crate::state::walk_fields!(Reu {
    ram, status, command, now, written, int_mask, control, bus, irq, wrap, ram_mask, kept, no_bank, big_chips,
});

/// What a register write asks for.
#[derive(PartialEq, Eq, Clone, Copy)]
pub(crate) enum Start {
    No,
    /// The transfer begins with the CPU's next read.
    Now,
    /// It waits for a write to $FF00.
    AtFf00,
}

impl Reu {
    /// A unit of 128, 256, 512, 1024, … 16384 KB, its RAM as VICE powers it up.
    pub fn new(kb: usize) -> Result<Self, String> {
        if !kb.is_power_of_two() || !(128..=16384).contains(&kb) {
            return Err(format!("no RAM expansion of {kb} KB (128, 256, 512, 1024, 2048, 4096, 8192 or 16384)"));
        }
        let mut u = Reu { ram: vec![0; kb << 10], bus: 0xff, wrap: 0x80000, ram_mask: 0x7ffff, kept: 0x7ffff, no_bank: 0xf8, big_chips: 0x10, ..Default::default() };
        if kb == 128 {
            (u.wrap, u.ram_mask, u.big_chips) = (0x20000, 0x1ffff, 0);
        } else if kb > 512 {
            (u.ram_mask, u.kept, u.no_bank) = ((kb << 10) as u32 - 1, (kb << 10) as u32 - 1, 0);
        }
        for (i, b) in u.ram.iter_mut().enumerate() {
            let odd = |on: bool| if on { 0xff } else { 0 };
            // blocks of 10.5 or 11 KB of each 256 KB come up the other way round
            let block = matches!((i >> 16) & 3, 0 | 1) && matches!(i & 0xffff, 0x2a00..=0x53ff | 0x8000..=0xabff | 0xd600..=0xffff)
                || matches!((i >> 16) & 3, 2 | 3) && matches!(i & 0xffff, 0..=0x29ff | 0x5400..=0x7fff | 0xac00..=0xd5ff);
            *b = 0xff ^ odd((i + 1) / 2 & 1 != 0) ^ odd(i >> 8 & 1 != 0) ^ odd(block);
        }
        u.reset();
        Ok(u)
    }

    pub(crate) fn bytes(&self) -> usize {
        self.ram.len()
    }

    /// The unit's RAM.
    pub fn ram(&mut self) -> &mut [u8] {
        &mut self.ram
    }

    fn reset(&mut self) {
        self.status = self.big_chips;
        self.command = NO_FF00;
        self.now = Counters { bank: self.no_bank, len: 0xffff, ..Default::default() };
        self.written = Counters { bank: self.no_bank, len: 0xffff, ..Default::default() };
        self.int_mask = 0x1f;
        self.control = 0x3f;
        self.irq = false;
    }

    pub(crate) fn peek(&self, addr: u16) -> u8 {
        match addr & 0x1f {
            0 => self.status,
            1 => self.command,
            2 => self.now.host as u8,
            3 => (self.now.host >> 8) as u8,
            4 => self.now.reu as u8,
            5 => (self.now.reu >> 8) as u8,
            6 => self.now.bank | 0xf8, // the upper bits of a larger unit cannot be read
            7 => self.now.len as u8,
            8 => (self.now.len >> 8) as u8,
            9 => self.int_mask,
            10 => self.control,
            _ => 0xff,
        }
    }

    /// Reading the status clears its upper three bits, and the interrupt.
    pub(crate) fn read(&mut self, addr: u16) -> u8 {
        let v = self.peek(addr);
        if addr & 0x1f == 0 {
            self.status &= 0x1f;
            self.irq = false;
        }
        v
    }

    pub(crate) fn write(&mut self, addr: u16, v: u8) -> Start {
        let low = |old: u16| old & 0xff00 | v as u16;
        let high = |old: u16| old & 0xff | (v as u16) << 8;
        let w = &mut self.written;
        match addr & 0x1f {
            1 => {
                self.command = v;
                return match (v & EXECUTE != 0, v & NO_FF00 != 0) {
                    (false, _) => Start::No,
                    (true, true) => Start::Now,
                    (true, false) => Start::AtFf00,
                };
            }
            2 => (w.host, self.now.host) = (low(w.host), low(w.host)),
            3 => (w.host, self.now.host) = (high(w.host), high(w.host)),
            4 => (w.reu, self.now.reu) = (low(w.reu), low(w.reu)),
            5 => (w.reu, self.now.reu) = (high(w.reu), high(w.reu)),
            6 => (w.bank, self.now.bank) = (v & !self.no_bank, v & !self.no_bank),
            7 => (w.len, self.now.len) = (low(w.len), low(w.len)),
            8 => (w.len, self.now.len) = (high(w.len), high(w.len)),
            9 => {
                self.int_mask = v | 0x1f;
                self.request(self.status);
            }
            10 => self.control = v | 0x3f,
            _ => {}
        }
        Start::No
    }

    /// The interrupt, if the mask lets one of the given status bits through.
    fn request(&mut self, bits: u8) {
        if self.int_mask & 0x80 != 0 && self.int_mask & bits & (END_OF_BLOCK | VERIFY_ERROR) != 0 {
            self.status |= PENDING;
            self.irq = true;
        }
    }

    fn get(&self, at: u32) -> u8 {
        self.ram.get((at & self.ram_mask) as usize).copied().unwrap_or(self.bus)
    }

    fn put(&mut self, at: u32, v: u8) {
        if let Some(b) = self.ram.get_mut((at & self.ram_mask) as usize) {
            *b = v;
        }
    }

    /// The transfer. The CPU stands before its read of `pc` and the bus is free; returns
    /// with the clock at the cycle that read gets. The unit has the bus for itself, so it
    /// is not at $DF00 while it runs (the machine passes it in from outside `bus`).
    pub(crate) fn transfer(&mut self, bus: &mut C64Bus, pc: u16) {
        let host_step = (self.control & 0x80 == 0) as u16;
        let reu_step = (self.control & 0x40 == 0) as u32;
        let mut host = self.now.host;
        let mut at = self.now.reu as u32 | (self.now.bank as u32) << 16;
        let mut left = if self.now.len == 0 { 0x10000 } else { self.now.len as u32 };
        let wrap = self.wrap;
        let next = move |host: &mut u16, at: &mut u32| {
            *host = host.wrapping_add(host_step);
            let n = (*at & 0x7ffff) + reu_step;
            *at = *at & 0xf80000 | if n == wrap { 0 } else { n };
        };
        // writes go on for one cycle after the VIC has asked for the bus
        let mut waits = 0;
        let mut waited = false;
        let mut written = |bus: &mut C64Bus| {
            waits = if bus.dma_cycle(pc) { waits + 1 } else { 0 };
            waited = waits > 1;
            if waited {
                bus.dma_wait(pc);
                waits = 0;
            }
            waited
        };
        let read = |bus: &mut C64Bus| {
            if bus.dma_cycle(pc) {
                bus.dma_wait(pc);
            }
        };
        let mut done = END_OF_BLOCK;
        match self.command & 3 {
            0 => {
                let mut v = 0;
                while left > 0 {
                    v = bus.dma_read(host);
                    read(bus);
                    self.put(at, v);
                    next(&mut host, &mut at);
                    left -= 1;
                }
                self.bus = v;
            }
            1 => {
                let mut late = false;
                while left > 0 {
                    self.bus = self.get(at);
                    bus.dma_write(host, self.bus);
                    late = written(bus);
                    next(&mut host, &mut at);
                    left -= 1;
                }
                if late {
                    read(bus);
                }
                self.bus = self.get(at);
            }
            2 => {
                let mut late = false;
                while left > 0 {
                    let theirs = self.get(at);
                    let ours = bus.dma_read(host);
                    read(bus);
                    self.put(at, ours);
                    bus.dma_write(host, theirs);
                    late = written(bus);
                    next(&mut host, &mut at);
                    left -= 1;
                }
                if late {
                    read(bus);
                }
            }
            _ => {
                done = 0;
                while left > 0 {
                    let same = self.get(at) == bus.dma_read(host);
                    read(bus);
                    next(&mut host, &mut at);
                    left -= 1;
                    if !same {
                        done = VERIFY_ERROR;
                        if left > 0 {
                            read(bus); // a difference costs a cycle, but not in the last byte
                        }
                        break;
                    }
                }
                // "end of block" also after a difference in the last byte, and in the one
                // before it if the last is the same
                if left == 0 || left == 1 && self.get(at) == bus.dma_read(host) {
                    done |= END_OF_BLOCK;
                }
            }
        }
        // the length register stops at 1
        let left = left.max(1);
        self.status |= done;
        if self.command & AUTOLOAD == 0 {
            if host_step != 0 {
                self.now.host = host;
            }
            if reu_step != 0 {
                (self.now.reu, self.now.bank) = (at as u16, ((at & self.kept) >> 16) as u8);
            }
            self.now.len = left as u16;
        } else {
            self.now = self.written;
        }
        self.request(done);
        self.command = self.command & !EXECUTE | NO_FF00;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bus;
    use crate::c64::{C64, Roms};

    /// A machine without a picture, a 512 KB unit in its port, its registers written.
    fn machine(host: u16, at: u32, len: u16) -> C64 {
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        m.bus.ram.fill(0);
        m.bus.write(0x0001, 0x35);
        m.bus.write(0x0000, 0x2f);
        m.bus.write(0xd011, 0);
        m.bus.tick(40_000); // no badlines from here on
        m.bus.set_reu(512).unwrap();
        m.bus.reu().unwrap().ram().fill(0);
        for (r, v) in [host as u8, (host >> 8) as u8, at as u8, (at >> 8) as u8, (at >> 16) as u8, len as u8, (len >> 8) as u8]
            .into_iter()
            .enumerate()
        {
            m.bus.write(0xdf02 + r as u16, v);
        }
        m.cpu.real_chip = true;
        m
    }

    /// STA $DF01 with `command`, then a NOP; the cycles both took.
    fn go(m: &mut C64, command: u8) -> u64 {
        m.bus.ram[0x1000..0x1004].copy_from_slice(&[0x8d, 0x01, 0xdf, 0xea]);
        m.cpu.pc = 0x1000;
        m.cpu.a = command;
        let from = m.bus.clock;
        m.step();
        m.step();
        m.bus.clock - from
    }

    #[test]
    fn a_byte_takes_one_cycle_and_a_swapped_one_two() {
        for (command, cycles) in [(0x10, 0), (0x90, 100), (0x91, 100), (0x92, 200), (0x93, 100)] {
            assert_eq!(go(&mut machine(0x4000, 0, 100), command), 6 + cycles, "command ${command:02x}");
        }
    }

    #[test]
    fn it_stashes_fetches_and_swaps() {
        let mut m = machine(0x4000, 0x2fffe, 4); // across a bank of the unit
        m.bus.ram[0x4000..0x4005].copy_from_slice(&[1, 2, 3, 4, 5]);
        go(&mut m, 0x90);
        assert_eq!(m.bus.reu().unwrap().ram()[0x2fffd..0x30003], [0, 1, 2, 3, 4, 0]);
        let regs: Vec<u8> = (0..9).map(|r| m.bus.peek(0xdf00 + r)).collect();
        assert_eq!(regs, [0x50, 0x10, 0x04, 0x40, 0x02, 0x00, 0xfb, 1, 0], "they point behind the block");
        assert_eq!((m.bus.read(0xdf00), m.bus.read(0xdf00)), (0x50, 0x10), "reading clears the flags");

        let mut m = machine(0x4000, 0x10, 3);
        m.bus.reu().unwrap().ram()[0x10..0x14].copy_from_slice(&[7, 8, 9, 10]);
        go(&mut m, 0x91);
        assert_eq!(m.bus.ram[0x4000..0x4004], [7, 8, 9, 0]);

        let mut m = machine(0x4000, 0x10, 2);
        m.bus.ram[0x4000..0x4002].copy_from_slice(&[1, 2]);
        m.bus.reu().unwrap().ram()[0x10..0x12].copy_from_slice(&[7, 8]);
        go(&mut m, 0x92);
        assert_eq!(m.bus.ram[0x4000..0x4002], [7, 8]);
        assert_eq!(m.bus.reu().unwrap().ram()[0x10..0x12], [1, 2]);
    }

    #[test]
    fn a_verify_stops_after_the_first_difference() {
        let mut m = machine(0x4000, 0, 100);
        assert_eq!(go(&mut m, 0x93), 106);
        assert_eq!(m.bus.peek(0xdf00), 0x50, "all the same");
        let mut m = machine(0x4000, 0, 100);
        m.bus.ram[0x4009] = 1;
        assert_eq!(go(&mut m, 0x93), 6 + 10 + 1);
        assert_eq!(m.bus.peek(0xdf00), 0x30);
        assert_eq!((m.bus.peek(0xdf02), m.bus.peek(0xdf07)), (10, 90));
    }

    #[test]
    fn an_address_can_stand_still_and_the_registers_come_back() {
        let mut m = machine(0x4000, 0, 16);
        m.bus.ram[0x4000] = 0x2a;
        m.bus.write(0xdf0a, 0x80); // the C64's address
        go(&mut m, 0xb0); // autoload
        assert_eq!(m.bus.reu().unwrap().ram()[..17], [[0x2a; 16].as_slice(), &[0]].concat());
        assert_eq!((m.bus.peek(0xdf02), m.bus.peek(0xdf04), m.bus.peek(0xdf07)), (0, 0, 16));
        // after a transfer without it the counted registers are the written ones again
        let mut m = machine(0x4000, 0x20, 16);
        go(&mut m, 0x90);
        assert_eq!((m.bus.peek(0xdf02), m.bus.peek(0xdf04), m.bus.peek(0xdf07)), (16, 0x30, 1));
        go(&mut m, 0xb0);
        assert_eq!((m.bus.peek(0xdf02), m.bus.peek(0xdf04), m.bus.peek(0xdf07)), (0, 0x20, 16));
        let mut m = machine(0x4000, 0, 16);
        m.bus.ram[0x400f] = 0x2b;
        m.bus.write(0xdf0a, 0x40); // the unit's
        go(&mut m, 0x90);
        assert_eq!(m.bus.reu().unwrap().ram()[..2], [0x2b, 0]);
    }

    #[test]
    fn a_transfer_can_wait_for_a_write_to_ff00() {
        let mut m = machine(0x4000, 0, 8);
        m.bus.ram[0x4000] = 0x2c;
        assert_eq!(go(&mut m, 0x80), 6);
        assert_eq!(m.bus.reu().unwrap().ram()[0], 0);
        m.bus.ram[0x1000..0x1004].copy_from_slice(&[0x8d, 0x00, 0xff, 0xea]);
        m.cpu.pc = 0x1000;
        let from = m.bus.clock;
        m.step();
        m.step();
        assert_eq!((m.bus.clock - from, m.bus.reu().unwrap().ram()[0]), (6 + 8, 0x2c));
    }

    #[test]
    fn the_end_of_a_block_interrupts_if_it_may() {
        for (mask, irq) in [(0x00, false), (0x80, false), (0x40, false), (0xc0, true)] {
            let mut m = machine(0x4000, 0, 8);
            m.bus.write(0xdf09, mask);
            m.cpu.p |= 4;
            go(&mut m, 0x90);
            assert_eq!((m.bus.irq_line(), m.bus.peek(0xdf00) & 0x80 != 0), (irq, irq), "mask ${mask:02x}");
            m.bus.read(0xdf00);
            assert!(!m.bus.irq_line());
        }
    }

    #[test]
    fn units_come_in_the_sizes_there_were() {
        for kb in [128, 256, 512, 16384] {
            assert_eq!(Reu::new(kb).unwrap().ram().len(), kb << 10);
        }
        for kb in [0, 64, 300, 32768] {
            assert!(Reu::new(kb).is_err());
        }
        // the address goes round at 512 KB, in a larger unit too
        for kb in [512, 1024] {
            let mut m = machine(0x4000, 0x7ffff, 2);
            m.bus.set_reu(kb).unwrap();
            m.bus.reu().unwrap().ram().fill(0);
            for (r, v) in [0, 0x40, 0xff, 0xff, 7, 2, 0].into_iter().enumerate() {
                m.bus.write(0xdf02 + r as u16, v);
            }
            m.bus.ram[0x4000..0x4002].copy_from_slice(&[1, 2]);
            go(&mut m, 0x90);
            let ram = m.bus.reu().unwrap().ram();
            assert_eq!((ram[0x7ffff], ram[0], ram.get(0x80000).map_or(0, |b| *b)), (1, 2, 0), "{kb} KB");
        }
    }
}
