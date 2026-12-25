//! The real NMOS 6502 where py65 differs from it (`Mpu::real_chip`). Not ported from py65:
//! written against Tom Harte's single-step tests (tests/harte.rs, 10,000 per opcode).
//!
//! - The 105 undocumented opcodes. The stable ones (SLO RLA SRE RRA SAX LAX DCP ISC ANC ALR
//!   ARR SBX SBC NOPs) are exact. The unstable ones follow the tests' chip: ANE and LXA with
//!   the constant $EE; SHA SHX SHY TAS store `register & (high byte + 1)` and, when the index
//!   crosses a page, put that value into the address's high byte too. A JAM stops the CPU.
//! - The chip's cycle counts for every opcode (py65 differs only in `DEC abs`).
//! - Every bus cycle: each cycle of an instruction is exactly one read or write, in the
//!   chip's order, the dummy reads included (an indexed access first reads the address
//!   with the uncorrected high byte, a read-modify-write writes the old value back, an
//!   implied instruction reads the byte after it, ...). A machine around the CPU can so
//!   let one cycle pass per access. Checked against every bus cycle of the tests.
//! - Interrupt entry and reset as on the chip (7 cycles each; reset only reads the
//!   stack, sets I and keeps A, X and Y).

use crate::{tables, Bus, Mpu, BREAK, CARRY, DECIMAL, INTERRUPT, IRQ_VECTOR, NEGATIVE, OVERFLOW, UNUSED, ZERO};

/// Base cycles per opcode on the chip (JAM: 2, it never ends).
#[rustfmt::skip]
pub const CYCLES: [u8; 256] = [
    7, 6, 2, 8, 3, 3, 5, 5, 3, 2, 2, 2, 4, 4, 6, 6,
    2, 5, 2, 8, 4, 4, 6, 6, 2, 4, 2, 7, 4, 4, 7, 7,
    6, 6, 2, 8, 3, 3, 5, 5, 4, 2, 2, 2, 4, 4, 6, 6,
    2, 5, 2, 8, 4, 4, 6, 6, 2, 4, 2, 7, 4, 4, 7, 7,
    6, 6, 2, 8, 3, 3, 5, 5, 3, 2, 2, 2, 3, 4, 6, 6,
    2, 5, 2, 8, 4, 4, 6, 6, 2, 4, 2, 7, 4, 4, 7, 7,
    6, 6, 2, 8, 3, 3, 5, 5, 4, 2, 2, 2, 5, 4, 6, 6,
    2, 5, 2, 8, 4, 4, 6, 6, 2, 4, 2, 7, 4, 4, 7, 7,
    2, 6, 2, 6, 3, 3, 3, 3, 2, 2, 2, 2, 4, 4, 4, 4,
    2, 6, 2, 6, 4, 4, 4, 4, 2, 5, 2, 5, 5, 5, 5, 5,
    2, 6, 2, 6, 3, 3, 3, 3, 2, 2, 2, 2, 4, 4, 4, 4,
    2, 5, 2, 5, 4, 4, 4, 4, 2, 4, 2, 4, 4, 4, 4, 4,
    2, 6, 2, 8, 3, 3, 5, 5, 2, 2, 2, 2, 4, 4, 6, 6,
    2, 5, 2, 8, 4, 4, 6, 6, 2, 4, 2, 7, 4, 4, 7, 7,
    2, 6, 2, 8, 3, 3, 5, 5, 2, 2, 2, 2, 4, 4, 6, 6,
    2, 5, 2, 8, 4, 4, 6, 6, 2, 4, 2, 7, 4, 4, 7, 7,
];

/// Like py65's extracycles, plus the undocumented opcodes whose page crossing costs a cycle:
/// NOP abs,X, LAX (zp),Y, LAX abs,Y and LAS abs,Y.
pub const EXTRA: [u8; 256] = {
    let mut t = tables::EXTRA;
    let extra = [0x1c, 0x3c, 0x5c, 0x7c, 0xdc, 0xfc, 0xb3, 0xbf, 0xbb];
    let mut i = 0;
    while i < extra.len() {
        t[extra[i]] = 1;
        i += 1;
    }
    t
};


/// How an instruction reaches its operand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Imp,
    Imm,
    Zp,
    ZpX,
    ZpY,
    Abs,
    AbsX,
    AbsY,
    IndX,
    IndY,
}

/// What the instruction does with the operand: indexed modes read the uncorrected address
/// first only on a page crossing for a read, always for a write or read-modify-write.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Read,
    Write,
}

/// The addressing mode by the opcode's columns (only for opcodes that use the generic
/// operand path).
const fn mode_of(op: u8) -> Mode {
    let (cc, bbb) = (op & 3, (op >> 2) & 7);
    match (cc, bbb) {
        (1 | 3, 0) => Mode::IndX,
        (1 | 3, 2) | (0 | 2, 0) => Mode::Imm,
        (_, 1) => Mode::Zp,
        (_, 3) => Mode::Abs,
        (1 | 3, 4) => Mode::IndY,
        (1 | 3, 6) => Mode::AbsY,
        (_, 5) if matches!(op, 0x96 | 0xb6 | 0x97 | 0xb7) => Mode::ZpY,
        (_, 5) => Mode::ZpX,
        (_, 7) if matches!(op, 0x9e | 0xbe | 0x9f | 0xbf) => Mode::AbsY,
        (_, 7) => Mode::AbsX,
        _ => Mode::Imp,
    }
}

const JAMS: [u8; 12] = [0x02, 0x12, 0x22, 0x32, 0x42, 0x52, 0x62, 0x72, 0x92, 0xb2, 0xd2, 0xf2];

impl Mpu {
    #[inline(always)]
    fn rd<B: Bus + ?Sized>(&mut self, bus: &mut B, addr: u16) -> u8 {
        self.processor_cycles = self.processor_cycles.wrapping_add(1);
        bus.read(addr)
    }

    #[inline(always)]
    fn wr<B: Bus + ?Sized>(&mut self, bus: &mut B, addr: u16, v: u8) {
        self.processor_cycles = self.processor_cycles.wrapping_add(1);
        bus.write(addr, v);
    }

    #[inline(always)]
    fn fetch<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u8 {
        let v = self.rd(bus, self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    #[inline(always)]
    fn push<B: Bus + ?Sized>(&mut self, bus: &mut B, v: u8) {
        self.wr(bus, 0x100 | self.sp as u16, v);
        self.sp = self.sp.wrapping_sub(1);
    }

    #[inline(always)]
    fn pull<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        self.rd(bus, 0x100 | self.sp as u16)
    }

    /// The cycle in which an implied instruction reads the byte after its opcode.
    #[inline(always)]
    fn dummy_pc<B: Bus + ?Sized>(&mut self, bus: &mut B) {
        self.rd(bus, self.pc);
    }

    /// Base address plus index: the uncorrected address is read first on a page crossing
    /// (always when writing). Returns (base, address).
    #[inline(always)]
    fn index_into<B: Bus + ?Sized>(&mut self, bus: &mut B, base: u16, index: u8, u: Use) -> u16 {
        let ad = base.wrapping_add(index as u16);
        let crossed = (ad ^ base) & 0xff00 != 0;
        if crossed || u == Use::Write {
            self.rd(bus, (base & 0xff00) | (ad & 0x00ff));
        }
        ad
    }

    /// The operand's address; the PC moves past the operand.
    #[inline(always)]
    fn address<B: Bus + ?Sized>(&mut self, bus: &mut B, mode: Mode, u: Use) -> u16 {
        match mode {
            Mode::Zp => self.fetch(bus) as u16,
            Mode::ZpX | Mode::ZpY => {
                let b = self.fetch(bus);
                self.rd(bus, b as u16);
                b.wrapping_add(if mode == Mode::ZpX { self.x } else { self.y }) as u16
            }
            Mode::Abs => {
                let lo = self.fetch(bus) as u16;
                lo | (self.fetch(bus) as u16) << 8
            }
            Mode::AbsX | Mode::AbsY => {
                let lo = self.fetch(bus) as u16;
                let base = lo | (self.fetch(bus) as u16) << 8;
                let index = if mode == Mode::AbsX { self.x } else { self.y };
                self.index_into(bus, base, index, u)
            }
            Mode::IndX => {
                let p = self.fetch(bus);
                self.rd(bus, p as u16);
                let p = p.wrapping_add(self.x);
                let lo = self.rd(bus, p as u16) as u16;
                lo | (self.rd(bus, p.wrapping_add(1) as u16) as u16) << 8
            }
            Mode::IndY => {
                let p = self.fetch(bus);
                let lo = self.rd(bus, p as u16) as u16;
                let base = lo | (self.rd(bus, p.wrapping_add(1) as u16) as u16) << 8;
                self.index_into(bus, base, self.y, u)
            }
            Mode::Imp | Mode::Imm => unreachable!(),
        }
    }

    #[inline(always)]
    fn load<B: Bus + ?Sized>(&mut self, bus: &mut B, op: u8) -> u8 {
        match mode_of(op) {
            Mode::Imm => self.fetch(bus),
            m => {
                let ad = self.address(bus, m, Use::Read);
                self.rd(bus, ad)
            }
        }
    }

    #[inline(always)]
    fn store<B: Bus + ?Sized>(&mut self, bus: &mut B, op: u8, v: u8) {
        let ad = self.address(bus, mode_of(op), Use::Write);
        self.wr(bus, ad, v);
    }

    /// Read, write the old value back, write `f(old)`; the accumulator form reads the byte
    /// after the opcode instead. Returns the new value.
    #[inline(always)]
    fn rmw<B: Bus + ?Sized>(&mut self, bus: &mut B, op: u8, f: impl FnOnce(&mut Self, u8) -> u8) -> u8 {
        match mode_of(op) {
            Mode::Imp => {
                self.dummy_pc(bus);
                self.a = f(self, self.a);
                self.a
            }
            m => {
                let ad = self.address(bus, m, Use::Write);
                let old = self.rd(bus, ad);
                self.wr(bus, ad, old);
                let new = f(self, old);
                self.wr(bus, ad, new);
                new
            }
        }
    }

    #[inline(always)]
    fn set_carry(&mut self, on: bool) {
        self.p = (self.p & !CARRY) | on as u8;
    }

    #[inline(always)]
    fn compare(&mut self, reg: u8, v: u8) {
        self.set_carry(reg >= v);
        self.flags_nz(reg.wrapping_sub(v));
    }

    fn asl_v(&mut self, v: u8) -> u8 {
        self.set_carry(v & 0x80 != 0);
        self.flags_nz(v << 1);
        v << 1
    }
    fn lsr_v(&mut self, v: u8) -> u8 {
        self.set_carry(v & 1 != 0);
        self.flags_nz(v >> 1);
        v >> 1
    }
    fn rol_v(&mut self, v: u8) -> u8 {
        let r = (v << 1) | (self.p & CARRY);
        self.set_carry(v & 0x80 != 0);
        self.flags_nz(r);
        r
    }
    fn ror_v(&mut self, v: u8) -> u8 {
        let r = (v >> 1) | ((self.p & CARRY) << 7);
        self.set_carry(v & 1 != 0);
        self.flags_nz(r);
        r
    }

    /// A branch: the offset; if taken one more cycle (the byte after it is read), and one
    /// more if the target lies in another page (the uncorrected address is read).
    #[inline(always)]
    fn branch<B: Bus + ?Sized>(&mut self, bus: &mut B, taken: bool) {
        let off = self.fetch(bus) as i8;
        if !taken {
            return;
        }
        self.dummy_pc(bus);
        let target = self.pc.wrapping_add(off as u16);
        if (target ^ self.pc) & 0xff00 != 0 {
            self.rd(bus, (self.pc & 0xff00) | (target & 0x00ff));
        }
        self.pc = target;
    }

    /// The pushes and vector fetch of BRK, IRQ and NMI. An IRQ or BRK whose vector is
    /// about to be fetched can be taken over by an NMI (`Bus::nmi_takes_over`).
    #[inline(always)]
    fn enter<B: Bus + ?Sized>(&mut self, bus: &mut B, vector: u16, pushed_p: u8) {
        self.push(bus, (self.pc >> 8) as u8);
        self.push(bus, self.pc as u8);
        self.push(bus, pushed_p);
        self.p |= INTERRUPT;
        let vector = if vector == IRQ_VECTOR && bus.nmi_takes_over() { crate::NMI_VECTOR } else { vector };
        let lo = self.rd(bus, vector) as u16;
        self.pc = lo | (self.rd(bus, vector.wrapping_add(1)) as u16) << 8;
    }

    /// IRQ or NMI entry: two reads of the PC (the instruction that would have come is
    /// fetched and dropped), the three pushes (B clear), the vector.
    pub(crate) fn interrupt_nmos<B: Bus + ?Sized>(&mut self, bus: &mut B, vector: u16) {
        self.dummy_pc(bus);
        self.dummy_pc(bus);
        self.p &= !BREAK;
        self.enter(bus, vector, self.p | UNUSED);
    }

    /// Reset: like an interrupt, but the three stack cycles are reads; I is set, A, X and Y
    /// keep their values.
    pub(crate) fn reset_nmos<B: Bus + ?Sized>(&mut self, bus: &mut B) {
        self.dummy_pc(bus);
        self.dummy_pc(bus);
        for _ in 0..3 {
            self.rd(bus, 0x100 | self.sp as u16);
            self.sp = self.sp.wrapping_sub(1);
        }
        self.p |= INTERRUPT | UNUSED;
        let lo = self.rd(bus, crate::RESET_VECTOR) as u16;
        let vector = lo | (self.rd(bus, crate::RESET_VECTOR + 1) as u16) << 8;
        self.pc = self.start_pc.unwrap_or(vector);
        self.jammed = false;
    }

    /// One instruction of the real chip, cycle by cycle; returns the opcode.
    pub(crate) fn step_nmos<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u8 {
        if self.jammed {
            // the stopped chip keeps reading $FFFF
            self.rd(bus, 0xffff);
            return self.jam_op;
        }
        let op = self.fetch(bus);
        match op {
            // ---- loads, ALU, compares ----
            0x01 | 0x05 | 0x09 | 0x0d | 0x11 | 0x15 | 0x19 | 0x1d => {
                self.a |= self.load(bus, op);
                self.flags_nz(self.a);
            }
            0x21 | 0x25 | 0x29 | 0x2d | 0x31 | 0x35 | 0x39 | 0x3d => {
                self.a &= self.load(bus, op);
                self.flags_nz(self.a);
            }
            0x41 | 0x45 | 0x49 | 0x4d | 0x51 | 0x55 | 0x59 | 0x5d => {
                self.a ^= self.load(bus, op);
                self.flags_nz(self.a);
            }
            0x61 | 0x65 | 0x69 | 0x6d | 0x71 | 0x75 | 0x79 | 0x7d => {
                let v = self.load(bus, op);
                self.adc_value(v);
            }
            0xe1 | 0xe5 | 0xe9 | 0xeb | 0xed | 0xf1 | 0xf5 | 0xf9 | 0xfd => {
                let v = self.load(bus, op);
                self.sbc_value(v);
            }
            0xc1 | 0xc5 | 0xc9 | 0xcd | 0xd1 | 0xd5 | 0xd9 | 0xdd => {
                let v = self.load(bus, op);
                self.compare(self.a, v);
            }
            0xe0 | 0xe4 | 0xec => {
                let v = self.load(bus, op);
                self.compare(self.x, v);
            }
            0xc0 | 0xc4 | 0xcc => {
                let v = self.load(bus, op);
                self.compare(self.y, v);
            }
            0xa1 | 0xa5 | 0xa9 | 0xad | 0xb1 | 0xb5 | 0xb9 | 0xbd => {
                self.a = self.load(bus, op);
                self.flags_nz(self.a);
            }
            0xa2 | 0xa6 | 0xae | 0xb6 | 0xbe => {
                self.x = self.load(bus, op);
                self.flags_nz(self.x);
            }
            0xa0 | 0xa4 | 0xac | 0xb4 | 0xbc => {
                self.y = self.load(bus, op);
                self.flags_nz(self.y);
            }
            0x24 | 0x2c => {
                let v = self.load(bus, op);
                self.p = (self.p & !(NEGATIVE | OVERFLOW | ZERO)) | (v & (NEGATIVE | OVERFLOW));
                if v & self.a == 0 {
                    self.p |= ZERO;
                }
            }

            // ---- stores ----
            0x81 | 0x85 | 0x8d | 0x91 | 0x95 | 0x99 | 0x9d => self.store(bus, op, self.a),
            0x86 | 0x8e | 0x96 => self.store(bus, op, self.x),
            0x84 | 0x8c | 0x94 => self.store(bus, op, self.y),

            // ---- read-modify-write ----
            0x06 | 0x0a | 0x0e | 0x16 | 0x1e => {
                self.rmw(bus, op, Self::asl_v);
            }
            0x26 | 0x2a | 0x2e | 0x36 | 0x3e => {
                self.rmw(bus, op, Self::rol_v);
            }
            0x46 | 0x4a | 0x4e | 0x56 | 0x5e => {
                self.rmw(bus, op, Self::lsr_v);
            }
            0x66 | 0x6a | 0x6e | 0x76 | 0x7e => {
                self.rmw(bus, op, Self::ror_v);
            }
            0xc6 | 0xce | 0xd6 | 0xde => {
                self.rmw(bus, op, |m, v| {
                    m.flags_nz(v.wrapping_sub(1));
                    v.wrapping_sub(1)
                });
            }
            0xe6 | 0xee | 0xf6 | 0xfe => {
                self.rmw(bus, op, |m, v| {
                    m.flags_nz(v.wrapping_add(1));
                    v.wrapping_add(1)
                });
            }

            // ---- implied ----
            0x18 | 0x38 | 0x58 | 0x78 | 0xb8 | 0xd8 | 0xf8 => {
                self.dummy_pc(bus);
                match op {
                    0x18 => self.p &= !CARRY,
                    0x38 => self.p |= CARRY,
                    0x58 => self.p &= !INTERRUPT,
                    0x78 => self.p |= INTERRUPT,
                    0xb8 => self.p &= !OVERFLOW,
                    0xd8 => self.p &= !DECIMAL,
                    _ => self.p |= DECIMAL,
                }
            }
            0xaa | 0xa8 | 0x8a | 0x98 | 0xba | 0x9a | 0xe8 | 0xc8 | 0xca | 0x88 => {
                self.dummy_pc(bus);
                match op {
                    0xaa => self.x = self.a,
                    0xa8 => self.y = self.a,
                    0x8a => self.a = self.x,
                    0x98 => self.a = self.y,
                    0xba => self.x = self.sp,
                    0x9a => {
                        self.sp = self.x;
                        return op; // TXS sets no flags
                    }
                    0xe8 => self.x = self.x.wrapping_add(1),
                    0xc8 => self.y = self.y.wrapping_add(1),
                    0xca => self.x = self.x.wrapping_sub(1),
                    _ => self.y = self.y.wrapping_sub(1),
                }
                let v = match op {
                    0xaa | 0xba | 0xe8 | 0xca => self.x,
                    0xa8 | 0xc8 | 0x88 => self.y,
                    _ => self.a,
                };
                self.flags_nz(v);
            }
            0xea | 0x1a | 0x3a | 0x5a | 0x7a | 0xda | 0xfa => self.dummy_pc(bus),

            // ---- stack ----
            0x48 => {
                self.dummy_pc(bus);
                self.push(bus, self.a);
            }
            0x08 => {
                self.dummy_pc(bus);
                self.push(bus, self.p | BREAK | UNUSED);
            }
            0x68 => {
                self.dummy_pc(bus);
                self.rd(bus, 0x100 | self.sp as u16);
                self.a = self.pull(bus);
                self.flags_nz(self.a);
            }
            0x28 => {
                self.dummy_pc(bus);
                self.rd(bus, 0x100 | self.sp as u16);
                self.p = self.pull(bus) | BREAK | UNUSED;
            }

            // ---- jumps, calls, returns ----
            0x4c => {
                let lo = self.fetch(bus) as u16;
                self.pc = lo | (self.rd(bus, self.pc) as u16) << 8;
            }
            0x6c => {
                let lo = self.fetch(bus) as u16;
                let ptr = lo | (self.fetch(bus) as u16) << 8;
                let lo = self.rd(bus, ptr) as u16;
                // the pointer's high byte comes from the same page
                self.pc = lo | (self.rd(bus, (ptr & 0xff00) | (ptr.wrapping_add(1) & 0xff)) as u16) << 8;
            }
            0x20 => {
                let lo = self.fetch(bus) as u16;
                self.rd(bus, 0x100 | self.sp as u16);
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                self.pc = lo | (self.rd(bus, self.pc) as u16) << 8;
            }
            0x60 => {
                self.dummy_pc(bus);
                self.rd(bus, 0x100 | self.sp as u16);
                let lo = self.pull(bus) as u16;
                self.pc = lo | (self.pull(bus) as u16) << 8;
                self.fetch(bus);
            }
            0x40 => {
                self.dummy_pc(bus);
                self.rd(bus, 0x100 | self.sp as u16);
                self.p = self.pull(bus) | BREAK | UNUSED;
                let lo = self.pull(bus) as u16;
                self.pc = lo | (self.pull(bus) as u16) << 8;
            }
            0x00 => {
                self.fetch(bus); // the padding byte
                self.p |= BREAK;
                self.enter(bus, IRQ_VECTOR, self.p | BREAK | UNUSED);
            }

            // ---- branches ----
            0x10 => self.branch(bus, self.p & NEGATIVE == 0),
            0x30 => self.branch(bus, self.p & NEGATIVE != 0),
            0x50 => self.branch(bus, self.p & OVERFLOW == 0),
            0x70 => self.branch(bus, self.p & OVERFLOW != 0),
            0x90 => self.branch(bus, self.p & CARRY == 0),
            0xb0 => self.branch(bus, self.p & CARRY != 0),
            0xd0 => self.branch(bus, self.p & ZERO == 0),
            0xf0 => self.branch(bus, self.p & ZERO != 0),

            // ---- undocumented ----
            _ if JAMS.contains(&op) => {
                self.dummy_pc(bus);
                self.jammed = true;
                self.jam_op = op;
            }
            // NOPs with an operand that is read and thrown away
            0x80 | 0x82 | 0x89 | 0xc2 | 0xe2 | 0x04 | 0x44 | 0x64 | 0x14 | 0x34 | 0x54 | 0x74 | 0xd4
            | 0xf4 | 0x0c | 0x1c | 0x3c | 0x5c | 0x7c | 0xdc | 0xfc => {
                self.load(bus, op);
            }
            // SLO: ASL memory, then ORA
            0x03 | 0x07 | 0x0f | 0x13 | 0x17 | 0x1b | 0x1f => {
                let new = self.rmw(bus, op, Self::asl_v);
                self.a |= new;
                self.flags_nz(self.a);
            }
            // RLA: ROL memory, then AND
            0x23 | 0x27 | 0x2f | 0x33 | 0x37 | 0x3b | 0x3f => {
                let new = self.rmw(bus, op, Self::rol_v);
                self.a &= new;
                self.flags_nz(self.a);
            }
            // SRE: LSR memory, then EOR
            0x43 | 0x47 | 0x4f | 0x53 | 0x57 | 0x5b | 0x5f => {
                let new = self.rmw(bus, op, Self::lsr_v);
                self.a ^= new;
                self.flags_nz(self.a);
            }
            // RRA: ROR memory, then ADC (with the carry the ROR produced)
            0x63 | 0x67 | 0x6f | 0x73 | 0x77 | 0x7b | 0x7f => {
                let new = self.rmw(bus, op, Self::ror_v);
                self.adc_value(new);
            }
            // DCP: DEC memory, then CMP
            0xc3 | 0xc7 | 0xcf | 0xd3 | 0xd7 | 0xdb | 0xdf => {
                let new = self.rmw(bus, op, |_, v| v.wrapping_sub(1));
                self.compare(self.a, new);
            }
            // ISC: INC memory, then SBC
            0xe3 | 0xe7 | 0xef | 0xf3 | 0xf7 | 0xfb | 0xff => {
                let new = self.rmw(bus, op, |_, v| v.wrapping_add(1));
                self.sbc_value(new);
            }
            // SAX: store A AND X
            0x83 | 0x87 | 0x8f | 0x97 => self.store(bus, op, self.a & self.x),
            // LAX: load A and X
            0xa3 | 0xa7 | 0xaf | 0xb3 | 0xb7 | 0xbf | 0xab => {
                let v = self.load(bus, op);
                // LXA (immediate) is unstable: the constant differs from chip to chip
                self.a = if op == 0xab { (self.a | 0xee) & v } else { v };
                self.x = self.a;
                self.flags_nz(self.a);
            }
            // ANC: AND, then carry = bit 7
            0x0b | 0x2b => {
                self.a &= self.fetch(bus);
                self.flags_nz(self.a);
                self.set_carry(self.a & 0x80 != 0);
            }
            // ALR: AND, then LSR A
            0x4b => {
                let t = self.a & self.fetch(bus);
                self.a = self.lsr_v(t);
            }
            // ARR: AND, then ROR A, with flags from the adder
            0x6b => {
                let t = self.a & self.fetch(bus);
                self.arr(t);
            }
            // ANE (XAA), unstable like LXA
            0x8b => {
                let v = self.fetch(bus);
                self.a = (self.a | bus.ane_constant()) & self.x & v;
                self.flags_nz(self.a);
            }
            // SBX (AXS): X = (A AND X) - operand, flags as CMP
            0xcb => {
                let t = self.a & self.x;
                let v = self.fetch(bus);
                self.compare(t, v);
                self.x = t.wrapping_sub(v);
            }
            // SHA, SHX, SHY, TAS: store a register AND (high byte of the base + 1)
            0x93 => {
                let p = self.fetch(bus);
                let lo = self.rd(bus, p as u16) as u16;
                let base = lo | (self.rd(bus, p.wrapping_add(1) as u16) as u16) << 8;
                self.store_and_high(bus, base, self.y, self.a & self.x);
            }
            0x9f | 0x9e | 0x9c | 0x9b => {
                let lo = self.fetch(bus) as u16;
                let base = lo | (self.fetch(bus) as u16) << 8;
                match op {
                    0x9f => self.store_and_high(bus, base, self.y, self.a & self.x),
                    0x9e => self.store_and_high(bus, base, self.y, self.x),
                    0x9c => self.store_and_high(bus, base, self.x, self.y),
                    _ => {
                        self.sp = self.a & self.x;
                        self.store_and_high(bus, base, self.y, self.sp);
                    }
                }
            }
            // LAS: A = X = SP = memory AND SP
            0xbb => {
                let v = self.load(bus, op) & self.sp;
                (self.a, self.x, self.sp) = (v, v, v);
                self.flags_nz(v);
            }
            _ => unreachable!("opcode {op:02x}"),
        }
        op
    }

    fn arr(&mut self, t: u8) {
        let carry_in = self.p & CARRY;
        let r = (t >> 1) | (carry_in << 7);
        self.p &= !(CARRY | OVERFLOW | NEGATIVE | ZERO);
        if self.p & DECIMAL == 0 {
            self.a = r;
            self.flags_nz(r);
            self.p |= (r >> 6) & CARRY;
            self.p |= (r ^ (r << 1)) & OVERFLOW;
        } else {
            self.p |= carry_in << 7;
            if r == 0 {
                self.p |= ZERO;
            }
            self.p |= (t ^ r) & OVERFLOW;
            let mut a = r;
            if (t & 0x0f) + (t & 0x01) > 5 {
                a = (a & 0xf0) | (a.wrapping_add(6) & 0x0f);
            }
            if (t as u16 & 0xf0) + (t as u16 & 0x10) > 0x50 {
                a = a.wrapping_add(0x60);
                self.p |= CARRY;
            }
            self.a = a;
        }
    }

    /// The uncorrected address is read, then the value stored; on a page crossing the
    /// value also replaces the address's high byte. If that read had to wait the AND is lost
    /// (`Bus::read_waited`), but not in the address (VICE `SET_ABS_SH_I`).
    #[inline(always)]
    fn store_and_high<B: Bus + ?Sized>(&mut self, bus: &mut B, base: u16, index: u8, reg: u8) {
        let value = reg & ((base >> 8) as u8).wrapping_add(1);
        let mut ad = base.wrapping_add(index as u16);
        self.rd(bus, (base & 0xff00) | (ad & 0x00ff));
        if (ad ^ base) & 0xff00 != 0 {
            ad = ((value as u16) << 8) | (ad & 0x00ff);
        }
        self.wr(bus, ad, if bus.read_waited() { reg } else { value });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 64 KB that logs every access: (address, value, write).
    struct Log {
        mem: Vec<u8>,
        trace: Vec<(u16, u8, bool)>,
    }
    impl Bus for Log {
        fn read(&mut self, a: u16) -> u8 {
            let v = self.mem[a as usize];
            self.trace.push((a, v, false));
            v
        }
        fn write(&mut self, a: u16, v: u8) {
            self.trace.push((a, v, true));
            self.mem[a as usize] = v;
        }
    }

    fn chip() -> (Mpu, Log) {
        let mut bus = Log { mem: vec![0; 0x10000], trace: Vec::new() };
        let mut m = Mpu::with_start_pc(&mut bus, Some(0x8000));
        m.real_chip = true;
        bus.mem[0xfffc..].copy_from_slice(&[0x00, 0x90, 0x00, 0xa0]); // reset $9000, IRQ $A000
        bus.mem[0xfffa..0xfffc].copy_from_slice(&[0x00, 0xb0]); // NMI $B000
        bus.trace.clear();
        (m, bus)
    }

    #[test]
    fn reset_reads_the_stack_sets_i_and_keeps_the_registers() {
        let (mut m, mut bus) = chip();
        (m.pc, m.sp, m.a, m.x, m.y, m.p) = (0x1234, 0x80, 0x42, 0xca, 0xfe, 0x29);
        m.start_pc = None;
        bus.mem[0x1234] = 0x02; // JAM
        m.step(&mut bus);
        assert!(m.jammed);
        let before = m.processor_cycles;
        bus.trace.clear();
        m.reset(&mut bus);
        assert_eq!((m.pc, m.sp, m.a, m.x, m.y, m.p), (0x9000, 0x7d, 0x42, 0xca, 0xfe, 0x2d));
        assert!(!m.jammed);
        assert_eq!(m.processor_cycles - before, 7);
        let addrs: Vec<(u16, bool)> = bus.trace.iter().map(|t| (t.0, t.2)).collect();
        assert_eq!(
            addrs,
            [(0x1235, false), (0x1235, false), (0x180, false), (0x17f, false), (0x17e, false), (0xfffc, false), (0xfffd, false)]
        );
        m.irq(&mut bus); // I is set: ignored
        assert_eq!(m.pc, 0x9000);
    }

    #[test]
    fn irq_and_nmi_entry_take_seven_cycles_on_the_bus() {
        for (vector, target) in [(crate::IRQ_VECTOR, 0xa000), (crate::NMI_VECTOR, 0xb000)] {
            let (mut m, mut bus) = chip();
            (m.pc, m.sp, m.p) = (0x1234, 0xff, 0x20 | BREAK);
            let before = m.processor_cycles;
            if vector == crate::IRQ_VECTOR {
                m.irq(&mut bus);
            } else {
                m.nmi(&mut bus);
            }
            assert_eq!(m.processor_cycles - before, 7);
            assert_eq!(
                bus.trace,
                [
                    (0x1234, 0, false),
                    (0x1234, 0, false),
                    (0x1ff, 0x12, true),
                    (0x1fe, 0x34, true),
                    (0x1fd, 0x20, true), // B clear, U set
                    (vector, bus.mem[vector as usize], false),
                    (vector + 1, bus.mem[vector as usize + 1], false),
                ]
            );
            assert_eq!((m.pc, m.sp, m.p & INTERRUPT), (target, 0xfc, INTERRUPT));
        }
    }

    /// A bus whose NMI takes over the next IRQ or BRK entry.
    struct Takeover(Log);
    impl Bus for Takeover {
        fn read(&mut self, a: u16) -> u8 {
            self.0.read(a)
        }
        fn write(&mut self, a: u16, v: u8) {
            self.0.write(a, v)
        }
        fn nmi_takes_over(&mut self) -> bool {
            true
        }
    }

    #[test]
    fn an_nmi_can_take_over_brk_and_irq_but_not_itself() {
        for op in ["brk", "irq", "nmi"] {
            let (mut m, bus) = chip();
            let mut bus = Takeover(bus);
            m.pc = 0x1234;
            match op {
                "brk" => {
                    m.step(&mut bus);
                    assert_eq!(bus.0.mem[0x1fd] & BREAK, BREAK, "BRK's push keeps B");
                }
                "irq" => m.irq(&mut bus),
                _ => m.nmi(&mut bus),
            }
            assert_eq!(m.pc, 0xb000, "{op}");
            assert_eq!(bus.0.trace.len(), 7);
        }
    }

    #[test]
    fn jam_stops_the_cpu_reading_ffff_until_reset() {
        let (mut m, mut bus) = chip();
        m.pc = 0x1234;
        bus.mem[0x1234] = 0x02;
        assert_eq!(m.step(&mut bus), 0x02);
        assert_eq!(bus.trace, [(0x1234, 0x02, false), (0x1235, 0, false)]);
        for _ in 0..3 {
            bus.trace.clear();
            let c = m.processor_cycles;
            assert_eq!(m.step(&mut bus), 0x02);
            assert_eq!((m.processor_cycles - c, &bus.trace[..]), (1, &[(0xffff, 0xa0, false)][..]));
        }
        m.irq(&mut bus);
        m.nmi(&mut bus);
        assert_eq!(m.pc, 0x1235, "a stopped CPU takes no interrupts");
        // leaving real-chip mode does not start it again
        m.real_chip = false;
        bus.trace.clear();
        assert_eq!(m.step(&mut bus), 0x02);
        assert_eq!((m.pc, &bus.trace[..]), (0x1235, &[(0xffff, 0xa0, false)][..]));
        m.reset(&mut bus);
        assert!(!m.jammed);
    }

    #[test]
    fn documented_opcodes_cost_what_py65_says_except_dec_abs() {
        for op in 0..256 {
            if tables::CYCLES[op] != 0 && op != 0xce {
                assert_eq!(CYCLES[op], tables::CYCLES[op], "opcode {op:02x}");
            }
        }
        assert_eq!((tables::CYCLES[0xce], CYCLES[0xce]), (3, 6));
    }
}
