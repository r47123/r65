//! r65: a Rust port of py65's NMOS 6502 core (`py65/devices/mpu6502.py`).
//!
//! Goal: the same result as py65, step for step: registers, cycle counts, and
//! the exact order of memory reads and writes (so memory-mapped I/O hooks see
//! what they saw under py65). py65's quirks are kept on purpose; see README.md.
//!
//! py65 is Copyright (c) 2008-2026, Mike Naberezny and contributors,
//! BSD-3-Clause (LICENSE-py65). This port is derived from it.

pub mod addressing;
pub mod assembler;
pub mod back;
pub mod c64;
pub mod cart;
mod colorram;
pub mod drive1541;
pub mod explore;
#[doc(hidden)]
pub mod files;
pub mod gcr;
pub mod input;
pub mod nmos;
mod p64;
pub mod profile;
pub mod psid;
pub mod reu;
pub mod screen;
pub mod sid;
pub mod sidsound;
pub mod state;
mod dispatch;
mod eapi;
pub mod disassembler;
pub mod tables;
pub mod via;
pub mod vicerand;
mod vicdraw;

/// Memory as the CPU sees it. Every byte py65 fetches through `memory[...]` or
/// `ByteAt` arrives here as one `read`, every store as one `write`, in the
/// same order, so a `Bus` can do memory-mapped I/O.
pub trait Bus {
    fn read(&mut self, addr: u16) -> u8;
    fn write(&mut self, addr: u16, value: u8);
    /// Real-chip mode only: asked when a BRK or IRQ entry has pushed the flags and is about
    /// to fetch the IRQ vector. True means an NMI came in time to take it over: the chip
    /// fetches the NMI vector instead (what it pushed stays).
    fn nmi_takes_over(&mut self) -> bool {
        false
    }
    /// Real-chip mode only: the read just made had to wait (on a C64 the VIC had the bus).
    /// Of the unstable opcodes SHA, SHX, SHY and SHS then store the register as it is,
    /// without the AND with the high byte + 1.
    fn read_waited(&self) -> bool {
        false
    }
    /// Real-chip mode only: the constant ANE ($8B) ORs into A; it differs from chip to chip.
    fn ane_constant(&self) -> u8 {
        0xee
    }
}

impl Bus for [u8; 0x10000] {
    #[inline(always)]
    fn read(&mut self, addr: u16) -> u8 {
        self[addr as usize]
    }
    #[inline(always)]
    fn write(&mut self, addr: u16, value: u8) {
        self[addr as usize] = value;
    }
}

pub const NEGATIVE: u8 = 128;
pub const OVERFLOW: u8 = 64;
pub const UNUSED: u8 = 32;
pub const BREAK: u8 = 16;
pub const DECIMAL: u8 = 8;
pub const INTERRUPT: u8 = 4;
pub const ZERO: u8 = 2;
pub const CARRY: u8 = 1;

pub const RESET_VECTOR: u16 = 0xfffc;
pub const NMI_VECTOR: u16 = 0xfffa;
pub const IRQ_VECTOR: u16 = 0xfffe;

/// The CPU state, field for field as in py65's `MPU`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mpu {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub p: u8,
    pub pc: u16,
    /// py65 `processorCycles`. py65's integer is unbounded; this one wraps at 2^64
    /// (584 years of cycles at 1 GHz).
    pub processor_cycles: u64,
    /// py65 `excycles`: extra cycles of the last instruction (page crossing, taken branch).
    pub excycles: u32,
    /// py65 `addcycles`: the `extracycles` table entry of the last opcode (0, 1 or 2);
    /// non-zero makes a page crossing cost one extra cycle.
    pub addcycles: u8,
    /// py65 `start_pc`: where `reset` puts the PC; `None` = use the reset vector.
    pub start_pc: Option<u16>,
    /// Not in py65 (off by default): read-modify-write instructions with a memory operand
    /// (ASL LSR ROL ROR INC DEC) write the unchanged value back before the result, as the
    /// real NMOS 6502 does. Memory-mapped I/O sees both writes: `ASL $D019` acknowledges
    /// a VIC interrupt through the first one.
    pub rmw_double_write: bool,
    /// Not in py65 (off by default): behave like the real NMOS 6502 where py65 does not.
    /// The 105 undocumented opcodes execute (see `nmos`), every opcode costs the chip's
    /// cycles (`DEC abs` 6, not 3), and read-modify-write instructions write twice.
    pub real_chip: bool,
    /// Real-chip mode only: a JAM opcode ($02, $12, ... $F2) has stopped the CPU. `step`
    /// then only lets one cycle pass, and interrupts are ignored, until `reset`, also if
    /// `real_chip` is switched off meanwhile.
    pub jammed: bool,
    jam_op: u8,
}

state::walk_fields!(Mpu {
    a, x, y, sp, p, pc, processor_cycles, excycles, addcycles, start_pc, rmw_double_write, real_chip, jammed, jam_op,
});

/// Why [`Mpu::call`] did not come back; `pc` is where the CPU stood.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallError {
    /// A JAM opcode at `pc` stopped the CPU (real-chip mode), or it was stopped already.
    Jam { pc: u16 },
    /// Not back within `max_cycles`; `pc` is the instruction that would come next.
    Timeout { pc: u16 },
    /// The routine took its return address off the stack, or changed it, and went
    /// elsewhere: `pc` is the instruction that did it (the `PLA` that pulled the address,
    /// or the `RTS`/`RTI` that left for another place).
    PulledReturn { pc: u16 },
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::Jam { pc } => write!(f, "the CPU jammed at ${pc:04x}"),
            CallError::Timeout { pc } => write!(f, "not back in time (the CPU is at ${pc:04x})"),
            CallError::PulledReturn { pc } => write!(f, "the routine does not return to its caller (${pc:04x} drops or changes the return address)"),
        }
    }
}

impl std::error::Error for CallError {}

impl Mpu {
    /// Like py65's `MPU(memory)`: py65's default start PC is $0000 (not the reset vector).
    pub fn new<B: Bus + ?Sized>(bus: &mut B) -> Self {
        Self::with_start_pc(bus, Some(0))
    }

    /// Like py65's `MPU(memory, pc)`; `None` takes the PC from the reset vector.
    pub fn with_start_pc<B: Bus + ?Sized>(bus: &mut B, start_pc: Option<u16>) -> Self {
        let mut m = Mpu {
            a: 0,
            x: 0,
            y: 0,
            sp: 0,
            p: 0,
            pc: 0,
            processor_cycles: 0,
            excycles: 0,
            addcycles: 0,
            start_pc,
            rmw_double_write: false,
            real_chip: false,
            jammed: false,
            jam_op: 0,
        };
        m.reset(bus);
        m
    }

    /// Execute one instruction; returns the opcode it fetched (a jammed CPU: the JAM opcode).
    #[inline]
    pub fn step<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u8 {
        if self.real_chip || self.jammed {
            // every bus access is one cycle; excycles as py65 would count them
            let before = self.processor_cycles;
            let jammed = self.jammed;
            let op = self.step_nmos(bus);
            if !jammed {
                let spent = self.processor_cycles.wrapping_sub(before) as u32;
                self.excycles = spent.saturating_sub(nmos::CYCLES[op as usize] as u32);
                self.addcycles = nmos::EXTRA[op as usize];
            }
            return op;
        }
        let op = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        self.excycles = 0;
        self.addcycles = tables::EXTRA[op as usize];
        self.execute(bus, op);
        self.processor_cycles =
            self.processor_cycles.wrapping_add(tables::CYCLES[op as usize] as u64 + self.excycles as u64);
        op
    }

    /// Call the routine at `addr` as a `JSR` would and run it to its `RTS`: gives the cycles
    /// from its first instruction to the end of that `RTS` (a `JSR`'s own 6 not counted).
    /// A, X, Y, the flags and the stack pointer go in as they are and come out as the
    /// routine left them; the PC is afterwards what it was before.
    ///
    /// The return address goes on the stack at SP, so SP needs to point at free stack
    /// ($FF after `new`). The routine may call others, itself too, use the stack, and pull
    /// its return address as long as it puts it back. No interrupts are taken. After an
    /// error the CPU stands where it stopped, stack included: set `sp` before the next call.
    ///
    /// ```
    /// let mut mem = Box::new([0u8; 0x10000]);
    /// mem[0x1000..0x1003].copy_from_slice(&[0xe8, 0xe8, 0x60]); // INX INX RTS
    /// let mut cpu = r65::Mpu::new(&mut *mem);
    /// cpu.x = 5;
    /// assert_eq!(cpu.call(&mut *mem, 0x1000, 100), Ok(10));
    /// assert_eq!(cpu.x, 7);
    /// ```
    pub fn call<B: Bus + ?Sized>(&mut self, bus: &mut B, addr: u16, max_cycles: u64) -> Result<u64, CallError> {
        if self.jammed {
            return Err(CallError::Jam { pc: self.pc.wrapping_sub(1) });
        }
        let back = self.pc;
        self.st_push_word(bus, back.wrapping_sub(1));
        let home = self.sp; // where the return address is on top
        self.pc = addr;
        let start = self.processor_cycles;
        let mut pulled = None; // the instruction that pulled the return address
        let mut inner = 0; // calls made while it was off the stack
        let mut moved = false; // TXS put SP above it: a second stack, or data in the page
        // RTS RTI PLA PLP JSR PHA PHP TXS: what the check below looks at
        const STACK_OP: [bool; 256] = {
            let mut t = [false; 256];
            let ops = [0x60, 0x40, 0x68, 0x28, 0x20, 0x48, 0x08, 0x9a];
            let mut i = 0;
            while i < ops.len() {
                t[ops[i]] = true;
                i += 1;
            }
            t
        };
        // py65 mode charges nothing for undocumented opcodes: count instructions too
        for _ in 0..=max_cycles {
            let (pc, sp) = (self.pc, self.sp);
            let op = self.step(bus);
            let used = self.processor_cycles.wrapping_sub(start);
            if self.jammed {
                return Err(CallError::Jam { pc });
            }
            if used > max_cycles {
                break;
            }
            if !STACK_OP[op as usize] {
                continue;
            }
            let own = home.wrapping_sub(sp); // the routine's bytes on top of its return address
            match op {
                0x60 if own == 0 && self.pc == back && pulled.is_none() => return Ok(used),
                0x60 if inner > 0 => inner -= 1,
                0x60 | 0x40 if pulled.is_some() => break,
                0x60 if own <= 1 && !moved => return Err(CallError::PulledReturn { pc }),
                0x40 if own <= 2 && !moved => return Err(CallError::PulledReturn { pc }),
                0x68 | 0x28 if own == 0 && !moved && pulled.is_none() => pulled = Some(pc),
                0x20 if pulled.is_some() => inner += 1,
                0x48 | 0x08 if self.sp == home && inner == 0 => pulled = None, // put back
                0x9a => {
                    moved = (home.wrapping_sub(self.sp) as i8) < 0;
                    (pulled, inner) = (None, 0);
                }
                _ => {}
            }
        }
        Err(match pulled {
            Some(pc) => CallError::PulledReturn { pc },
            None => CallError::Timeout { pc: self.pc },
        })
    }

    /// The cycles `step` charges for this opcode before page-crossing and branch extras,
    /// in the current mode.
    #[inline]
    pub fn base_cycles(&self, op: u8) -> u8 {
        if self.real_chip {
            nmos::CYCLES[op as usize]
        } else {
            tables::CYCLES[op as usize]
        }
    }

    /// py65's reset: PC from `start_pc` or the vector, SP $FF, A X Y 0, P B|U, the cycle
    /// counter 0. In real-chip mode the chip's: 7 cycles (counted on), the three stack
    /// cycles read, I set, A X Y kept (`nmos`).
    pub fn reset<B: Bus + ?Sized>(&mut self, bus: &mut B) {
        if self.real_chip {
            self.reset_nmos(bus);
            return;
        }
        self.pc = match self.start_pc {
            Some(pc) => pc,
            None => self.word_at(bus, RESET_VECTOR),
        };
        self.sp = 0xff;
        self.a = 0;
        self.x = 0;
        self.y = 0;
        self.p = BREAK | UNUSED;
        self.processor_cycles = 0;
        self.jammed = false;
    }

    /// A normal IRQ; ignored while the I flag is set. Like py65 it clears B in P itself.
    pub fn irq<B: Bus + ?Sized>(&mut self, bus: &mut B) {
        if self.p & INTERRUPT != 0 || self.jammed {
            return;
        }
        self.interrupt(bus, IRQ_VECTOR);
    }

    /// Not in py65: take the IRQ without looking at the I flag. For a machine that has
    /// applied the chip's rule itself (after SEI the chip still goes by the old flag).
    pub fn irq_now<B: Bus + ?Sized>(&mut self, bus: &mut B) {
        if self.jammed {
            return;
        }
        self.interrupt(bus, IRQ_VECTOR);
    }

    pub fn nmi<B: Bus + ?Sized>(&mut self, bus: &mut B) {
        if self.jammed {
            return;
        }
        self.interrupt(bus, NMI_VECTOR);
    }

    fn interrupt<B: Bus + ?Sized>(&mut self, bus: &mut B, vector: u16) {
        if self.real_chip {
            self.interrupt_nmos(bus, vector);
            return;
        }
        self.st_push_word(bus, self.pc);
        self.p &= !BREAK;
        self.st_push(bus, self.p | UNUSED);
        self.p |= INTERRUPT;
        self.pc = self.word_at(bus, vector);
        self.processor_cycles = self.processor_cycles.wrapping_add(7);
    }

    // ---- memory helpers (py65 ByteAt / WordAt / WrapAt) ----
    // py65 raises IndexError when an access runs past $FFFF; here it wraps, as the chip does.

    #[inline(always)]
    fn byte_at<B: Bus + ?Sized>(&self, bus: &mut B, addr: u16) -> u8 {
        bus.read(addr)
    }

    #[inline(always)]
    pub(crate) fn word_at<B: Bus + ?Sized>(&self, bus: &mut B, addr: u16) -> u16 {
        let lo = bus.read(addr) as u16;
        let hi = bus.read(addr.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    /// Word whose high byte comes from the same page (the 6502's JMP ($xxFF) behaviour).
    #[inline(always)]
    pub(crate) fn wrap_at<B: Bus + ?Sized>(&self, bus: &mut B, addr: u16) -> u16 {
        let lo = bus.read(addr) as u16;
        let hi = bus.read((addr & 0xff00) | (addr.wrapping_add(1) & 0x00ff)) as u16;
        lo | (hi << 8)
    }

    // ---- addressing modes; the operand is at self.pc ----

    #[inline(always)]
    pub(crate) fn zp<B: Bus + ?Sized>(&self, bus: &mut B) -> u16 {
        self.byte_at(bus, self.pc) as u16
    }

    #[inline(always)]
    pub(crate) fn zp_x<B: Bus + ?Sized>(&self, bus: &mut B) -> u16 {
        self.x.wrapping_add(self.byte_at(bus, self.pc)) as u16
    }

    #[inline(always)]
    pub(crate) fn zp_y<B: Bus + ?Sized>(&self, bus: &mut B) -> u16 {
        self.y.wrapping_add(self.byte_at(bus, self.pc)) as u16
    }

    #[inline(always)]
    pub(crate) fn ind_x<B: Bus + ?Sized>(&self, bus: &mut B) -> u16 {
        let zp = self.byte_at(bus, self.pc).wrapping_add(self.x);
        self.wrap_at(bus, zp as u16)
    }

    #[inline(always)]
    pub(crate) fn ind_y<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u16 {
        let zp = self.byte_at(bus, self.pc);
        let a1 = self.wrap_at(bus, zp as u16);
        self.indexed(a1, self.y)
    }

    #[inline(always)]
    pub(crate) fn abs<B: Bus + ?Sized>(&self, bus: &mut B) -> u16 {
        self.word_at(bus, self.pc)
    }

    #[inline(always)]
    pub(crate) fn abs_x<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u16 {
        let a1 = self.word_at(bus, self.pc);
        self.indexed(a1, self.x)
    }

    #[inline(always)]
    pub(crate) fn abs_y<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u16 {
        let a1 = self.word_at(bus, self.pc);
        self.indexed(a1, self.y)
    }

    /// Base + index; one extra cycle on a page crossing, only for opcodes with extracycles.
    #[inline(always)]
    fn indexed(&mut self, a1: u16, index: u8) -> u16 {
        let a2 = a1.wrapping_add(index as u16);
        if self.addcycles != 0 && (a1 & 0xff00) != (a2 & 0xff00) {
            self.excycles += 1;
        }
        a2
    }

    #[inline(always)]
    fn branch_rel<B: Bus + ?Sized>(&mut self, bus: &mut B) {
        self.excycles += 1;
        let off = self.byte_at(bus, self.pc);
        self.pc = self.pc.wrapping_add(1);
        let addr = if off & NEGATIVE != 0 {
            self.pc.wrapping_sub((off ^ 0xff) as u16).wrapping_sub(1)
        } else {
            self.pc.wrapping_add(off as u16)
        };
        if (self.pc & 0xff00) != (addr & 0xff00) {
            self.excycles += 1;
        }
        self.pc = addr;
    }

    // ---- stack ----

    #[inline(always)]
    pub(crate) fn st_push<B: Bus + ?Sized>(&mut self, bus: &mut B, z: u8) {
        bus.write(0x100 | self.sp as u16, z);
        self.sp = self.sp.wrapping_sub(1);
    }

    #[inline(always)]
    pub(crate) fn st_pop<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        bus.read(0x100 | self.sp as u16)
    }

    #[inline(always)]
    pub(crate) fn st_push_word<B: Bus + ?Sized>(&mut self, bus: &mut B, z: u16) {
        self.st_push(bus, (z >> 8) as u8);
        self.st_push(bus, z as u8);
    }

    #[inline(always)]
    pub(crate) fn st_pop_word<B: Bus + ?Sized>(&mut self, bus: &mut B) -> u16 {
        let lo = self.st_pop(bus) as u16;
        let hi = self.st_pop(bus) as u16;
        lo | (hi << 8)
    }

    #[inline(always)]
    pub(crate) fn flags_nz(&mut self, value: u8) {
        self.p &= !(ZERO | NEGATIVE);
        if value == 0 {
            self.p |= ZERO;
        } else {
            self.p |= value & NEGATIVE;
        }
    }

    // ---- operations (py65 op*) ----

    pub(crate) fn brk<B: Bus + ?Sized>(&mut self, bus: &mut B) {
        // pc already points past the opcode; BRK pushes the address after its padding byte.
        let pc = self.pc.wrapping_add(1);
        self.st_push_word(bus, pc);
        self.p |= BREAK;
        self.st_push(bus, self.p | BREAK | UNUSED);
        self.p |= INTERRUPT;
        self.pc = self.word_at(bus, IRQ_VECTOR);
    }

    #[inline(always)]
    pub(crate) fn op_ora<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        self.a |= bus.read(ad);
        self.flags_nz(self.a);
    }

    #[inline(always)]
    pub(crate) fn op_and<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        self.a &= bus.read(ad);
        self.flags_nz(self.a);
    }

    #[inline(always)]
    pub(crate) fn op_eor<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        self.a ^= bus.read(ad);
        self.flags_nz(self.a);
    }

    #[inline(always)]
    pub(crate) fn op_lda<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        self.a = bus.read(ad);
        self.flags_nz(self.a);
    }

    #[inline(always)]
    pub(crate) fn op_ldx<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        self.x = bus.read(ad);
        self.flags_nz(self.x);
    }

    #[inline(always)]
    pub(crate) fn op_ldy<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        self.y = bus.read(ad);
        self.flags_nz(self.y);
    }

    #[inline(always)]
    pub(crate) fn op_sta<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        bus.write(ad, self.a);
    }

    #[inline(always)]
    pub(crate) fn op_stx<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        bus.write(ad, self.x);
    }

    #[inline(always)]
    pub(crate) fn op_sty<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        bus.write(ad, self.y);
    }

    #[inline(always)]
    pub(crate) fn op_bit<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        let t = bus.read(ad);
        self.p &= !(ZERO | NEGATIVE | OVERFLOW);
        if self.a & t == 0 {
            self.p |= ZERO;
        }
        self.p |= t & (NEGATIVE | OVERFLOW);
    }

    #[inline(always)]
    pub(crate) fn op_cmpr<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16, reg: u8) {
        let t = bus.read(ad);
        self.p &= !(CARRY | ZERO | NEGATIVE);
        if reg == t {
            self.p |= CARRY | ZERO;
        } else if reg > t {
            self.p |= CARRY;
        }
        self.p |= reg.wrapping_sub(t) & NEGATIVE;
    }

    #[inline(always)]
    pub(crate) fn op_bcl<B: Bus + ?Sized>(&mut self, bus: &mut B, flag: u8) {
        if self.p & flag != 0 {
            self.pc = self.pc.wrapping_add(1);
        } else {
            self.branch_rel(bus);
        }
    }

    #[inline(always)]
    pub(crate) fn op_bst<B: Bus + ?Sized>(&mut self, bus: &mut B, flag: u8) {
        if self.p & flag != 0 {
            self.branch_rel(bus);
        } else {
            self.pc = self.pc.wrapping_add(1);
        }
    }

    #[inline(always)]
    pub(crate) fn op_clr(&mut self, flag: u8) {
        self.p &= !flag;
    }

    #[inline(always)]
    pub(crate) fn op_set(&mut self, flag: u8) {
        self.p |= flag;
    }

    // Read-modify-write: None = the accumulator.

    #[inline(always)]
    fn rmw_load<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: Option<u16>) -> u8 {
        match ad {
            None => self.a,
            Some(ad) => bus.read(ad),
        }
    }

    #[inline(always)]
    fn rmw_store<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: Option<u16>, old: u8, v: u8) {
        match ad {
            None => self.a = v,
            Some(ad) => {
                if self.rmw_double_write {
                    bus.write(ad, old);
                }
                bus.write(ad, v)
            }
        }
    }

    #[inline(always)]
    pub(crate) fn op_asl<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: Option<u16>) {
        let old = self.rmw_load(bus, ad);
        let mut t = old;
        self.p &= !(CARRY | NEGATIVE | ZERO);
        if t & NEGATIVE != 0 {
            self.p |= CARRY;
        }
        t <<= 1;
        if t != 0 {
            self.p |= t & NEGATIVE;
        } else {
            self.p |= ZERO;
        }
        self.rmw_store(bus, ad, old, t);
    }

    #[inline(always)]
    pub(crate) fn op_lsr<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: Option<u16>) {
        let old = self.rmw_load(bus, ad);
        let mut t = old;
        self.p &= !(CARRY | NEGATIVE | ZERO);
        self.p |= t & 1;
        t >>= 1;
        if t == 0 {
            self.p |= ZERO;
        }
        self.rmw_store(bus, ad, old, t);
    }

    #[inline(always)]
    pub(crate) fn op_rol<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: Option<u16>) {
        let old = self.rmw_load(bus, ad);
        let mut t = old;
        if self.p & CARRY != 0 {
            if t & NEGATIVE == 0 {
                self.p &= !CARRY;
            }
            t = (t << 1) | 1;
        } else {
            if t & NEGATIVE != 0 {
                self.p |= CARRY;
            }
            t <<= 1;
        }
        self.flags_nz(t);
        self.rmw_store(bus, ad, old, t);
    }

    #[inline(always)]
    pub(crate) fn op_ror<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: Option<u16>) {
        let old = self.rmw_load(bus, ad);
        let mut t = old;
        if self.p & CARRY != 0 {
            if t & 1 == 0 {
                self.p &= !CARRY;
            }
            t = (t >> 1) | NEGATIVE;
        } else {
            if t & 1 != 0 {
                self.p |= CARRY;
            }
            t >>= 1;
        }
        self.flags_nz(t);
        self.rmw_store(bus, ad, old, t);
    }

    #[inline(always)]
    pub(crate) fn op_incr<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: Option<u16>) {
        let old = self.rmw_load(bus, ad);
        let t = old.wrapping_add(1);
        self.flags_nz(t);
        self.rmw_store(bus, ad, old, t);
    }

    #[inline(always)]
    pub(crate) fn op_decr<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: Option<u16>) {
        let old = self.rmw_load(bus, ad);
        let t = old.wrapping_sub(1);
        self.flags_nz(t);
        self.rmw_store(bus, ad, old, t);
    }

    #[inline(always)]
    pub(crate) fn op_adc<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        let data = bus.read(ad);
        self.adc_value(data);
    }

    #[inline(always)]
    pub(crate) fn op_sbc<B: Bus + ?Sized>(&mut self, bus: &mut B, ad: u16) {
        let data = bus.read(ad);
        self.sbc_value(data);
    }

    pub(crate) fn adc_value(&mut self, data: u8) {
        let data = data as u32;
        let a = self.a as u32;
        let c = (self.p & CARRY) as u32;
        if self.p & DECIMAL != 0 {
            let (mut halfcarry, mut decimalcarry, mut adjust0, mut adjust1) = (0, 0, 0, 0);
            let mut n0 = (data & 0xf) + (a & 0xf) + c;
            if n0 > 9 {
                adjust0 = 6;
                halfcarry = 1;
            }
            let mut n1 = ((data >> 4) & 0xf) + ((a >> 4) & 0xf) + halfcarry;
            if n1 > 9 {
                adjust1 = 6;
                decimalcarry = 1;
            }
            // the ALU outputs are not decimally adjusted
            n0 &= 0xf;
            n1 &= 0xf;
            let alu = (n1 << 4) + n0;
            // the final A contents will be decimally adjusted
            n0 = (n0 + adjust0) & 0xf;
            n1 = (n1 + adjust1) & 0xf;
            self.p &= !(CARRY | OVERFLOW | NEGATIVE | ZERO);
            if alu == 0 {
                self.p |= ZERO;
            } else {
                self.p |= (alu as u8) & NEGATIVE;
            }
            if decimalcarry == 1 {
                self.p |= CARRY;
            }
            if (!(a ^ data) & (a ^ alu)) & NEGATIVE as u32 != 0 {
                self.p |= OVERFLOW;
            }
            self.a = ((n1 << 4) + n0) as u8;
        } else {
            let result = data + a + c;
            self.p &= !(CARRY | OVERFLOW | NEGATIVE | ZERO);
            if (!(a ^ data) & (a ^ result)) & NEGATIVE as u32 != 0 {
                self.p |= OVERFLOW;
            }
            if result > 0xff {
                self.p |= CARRY;
            }
            let r = result as u8;
            if r == 0 {
                self.p |= ZERO;
            } else {
                self.p |= r & NEGATIVE;
            }
            self.a = r;
        }
    }

    pub(crate) fn sbc_value(&mut self, data: u8) {
        let data = data as u32;
        let a = self.a as u32;
        let c = (self.p & CARRY) as u32;
        let ndata = !data & 0xff;
        if self.p & DECIMAL != 0 {
            let (mut halfcarry, mut decimalcarry, mut adjust0, mut adjust1) = (1, 0, 0, 0);
            let n0 = (a & 0xf) + (ndata & 0xf) + c;
            if n0 <= 0xf {
                halfcarry = 0;
                adjust0 = 10;
            }
            let n1 = ((a >> 4) & 0xf) + ((ndata >> 4) & 0xf) + halfcarry;
            if n1 <= 0xf {
                adjust1 = 10 << 4;
            }
            // the ALU outputs are not decimally adjusted
            let mut alu = a + ndata + c;
            if alu > 0xff {
                decimalcarry = 1;
            }
            alu &= 0xff;
            // but the final result will be adjusted
            let r0 = (alu + adjust0) & 0xf;
            let r1 = ((alu + adjust1) >> 4) & 0xf;
            self.p &= !(CARRY | ZERO | NEGATIVE | OVERFLOW);
            if alu == 0 {
                self.p |= ZERO;
            } else {
                self.p |= (alu as u8) & NEGATIVE;
            }
            if decimalcarry == 1 {
                self.p |= CARRY;
            }
            if ((a ^ data) & (a ^ alu)) & NEGATIVE as u32 != 0 {
                self.p |= OVERFLOW;
            }
            self.a = ((r1 << 4) + r0) as u8;
        } else {
            let result = a + ndata + c;
            self.p &= !(CARRY | ZERO | OVERFLOW | NEGATIVE);
            if ((a ^ data) & (a ^ result)) & NEGATIVE as u32 != 0 {
                self.p |= OVERFLOW;
            }
            let r = result as u8;
            if r == 0 {
                self.p |= ZERO;
            }
            if result > 0xff {
                self.p |= CARRY;
            }
            self.p |= r & NEGATIVE;
            self.a = r;
        }
    }
}
