//! The MOS 6522 VIA as VICE's `viacore.c` emulates it (the two in the 1541).
//!
//! Derived from VICE 3.10's `src/core/viacore.c` (Andre Fachat, Andreas Boose, Olaf Seibert;
//! GPL-2.0-or-later, see NOTICE).
//!
//! Timers, interrupt flags, the handshake lines CA1/CA2/CB2 and the port callbacks follow
//! VICE's formulas and its timing conventions, so that a drive built on it runs cycle for
//! cycle as VICE's does:
//!
//! - A read happens at the cycle of the access (`clk`); a store's `rclk` is the cycle of the
//!   access too (VICE's core stores one cycle later and subtracts `write_offset` = 1). The
//!   port callbacks of a store see VICE's `*clk_ptr`, the cycle after the access.
//! - The timer events are VICE's alarms: they fire when the CPU starts an instruction at or
//!   after their clock, or before a register access that needs them (strictly earlier ones).
//!
//! Not emulated: the shift register (the 1541's DOS does not use it; its register is kept,
//! but no bit is shifted and its interrupt never comes, so drive code that sends or
//! receives through it waits for ever), CA2, CB1 and CB2 as inputs from outside (only CA1
//! has an entry, `signal_ca1`: in the 1541 the others are outputs or unconnected; CB2's
//! handshake output goes low and stays low), the port latches (VICE builds without them),
//! the parallel cable.
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

pub const PRB: usize = 0;
pub const PRA: usize = 1;
pub const DDRB: usize = 2;
pub const DDRA: usize = 3;
pub const T1CL: usize = 4;
pub const T1CH: usize = 5;
pub const T1LL: usize = 6;
pub const T1LH: usize = 7;
pub const T2CL: usize = 8; // T2LL on write
pub const T2CH: usize = 9; // T2LH on write
pub const SR: usize = 10;
pub const ACR: usize = 11;
pub const PCR: usize = 12;
pub const IFR: usize = 13;
pub const IER: usize = 14;
pub const PRA_NHS: usize = 15;

pub const IM_T1: u8 = 64;
pub const IM_T2: u8 = 32;
pub const IM_CB1: u8 = 16;
pub const IM_CB2: u8 = 8;
pub const IM_SR: u8 = 4;
pub const IM_CA1: u8 = 2;
pub const IM_CA2: u8 = 1;

const ACR_T1_PB7_USED: u8 = 0x80;
const ACR_T1_FREE_RUN: u8 = 0x40;
const ACR_T2_COUNTPB6: u8 = 0x20;
const ACR_SR_CONTROL: u8 = 0x1c;

/// VICE's `FULL_CYCLE_2`: a timer period is latch + 2 cycles.
const FULL_CYCLE_2: u64 = 2;

/// What the chip is wired to. `clk` is VICE's `*clk_ptr` at the time of the call.
pub trait ViaPorts {
    /// Port A as an input (`regs` holds PRA and DDRA).
    fn read_pra(&mut self, regs: &[u8; 16], clk: u64) -> u8;
    /// Port B as an input; the chip then puts the output bits over it itself.
    fn read_prb(&mut self, regs: &[u8; 16], clk: u64) -> u8;
    /// A store to PRA or DDRA: `byte` = PRA | !DDRA.
    fn store_pra(&mut self, byte: u8, old: u8, clk: u64);
    /// A store to PRB or DDRB: `byte` = PRB | !DDRB (bit 7 from timer 1 if it drives PB7).
    fn store_prb(&mut self, byte: u8, old: u8, clk: u64);
    fn set_ca2(&mut self, state: bool, clk: u64);
    fn set_cb2(&mut self, state: bool, clk: u64);
    /// A store to the PCR, after CA2/CB2 have been set.
    fn store_pcr(&mut self, _byte: u8, _clk: u64) {}
}

#[derive(Clone, Debug)]
pub struct Via {
    pub regs: [u8; 16],
    pub ifr: u8,
    pub ier: u8,
    tal: u64,
    t1reload: u64,
    t1zero: u64,
    t1_pb7: u8,
    t2cl: u8,
    t2ch: u8,
    t2zero: u64,
    t2xx00: bool,
    t2_irq_allowed: bool,
    t1_alarm: Option<u64>,
    t2_zero_alarm: Option<u64>,
    t2_underflow_alarm: Option<u64>,
    oldpa: u8,
    oldpb: u8,
    ca2_out: bool,
    cb2_out: bool,
    /// The interrupt output (IFR & IER).
    pub irq: bool,
    /// The clock of the last rise of `irq`, not yet taken by the CPU's bookkeeping.
    pub rose: Option<u64>,
}

crate::state::walk_fields!(Via {
    regs, ifr, ier, tal, t1reload, t1zero, t1_pb7, t2cl, t2ch, t2zero, t2xx00, t2_irq_allowed, t1_alarm,
    t2_zero_alarm, t2_underflow_alarm, oldpa, oldpb, ca2_out, cb2_out, irq, rose,
});

impl Default for Via {
    fn default() -> Self {
        Self::new()
    }
}

impl Via {
    pub fn new() -> Self {
        // VICE's viacore_setup_context: the timer latches are not 0 at power-up, and a
        // reset leaves them alone (the 1541-II ROM's ATN timeout relies on T1LL = $FF)
        let mut regs = [0; 16];
        regs[4] = 0xff;
        regs[6] = 0xff;
        regs[5] = 223;
        regs[7] = 223;
        regs[8] = 0xff;
        regs[9] = 0xff;
        Via {
            regs,
            ifr: 0,
            ier: 0,
            tal: 0xffff,
            t1reload: 0,
            t1zero: 0,
            t1_pb7: 0x80,
            t2cl: 0xff,
            t2ch: 0xff,
            t2zero: 0,
            t2xx00: false,
            t2_irq_allowed: false,
            t1_alarm: None,
            t2_zero_alarm: None,
            t2_underflow_alarm: None,
            oldpa: 0,
            oldpb: 0,
            ca2_out: true,
            cb2_out: true,
            irq: false,
            rose: None,
        }
    }

    /// `viacore_reset`.
    pub fn reset<P: ViaPorts>(&mut self, p: &mut P, clk: u64) {
        // the timer registers (4-9) and the shift register keep their values
        self.regs[..4].fill(0);
        self.regs[11..].fill(0);
        self.tal = 0xffff;
        self.t2cl = 0xff;
        self.t2ch = 0xff;
        self.t1reload = clk;
        self.t2zero = clk;
        self.ier = 0;
        self.ifr = 0;
        self.t1_pb7 = 0x80;
        self.t2_irq_allowed = false;
        self.t1zero = 0;
        self.t2xx00 = false;
        self.t1_alarm = None;
        self.t2_zero_alarm = None;
        self.t2_underflow_alarm = None;
        self.update_irq(clk);
        self.oldpa = 0;
        self.oldpb = 0;
        self.ca2_out = true;
        self.cb2_out = true;
        p.set_ca2(true, clk);
        p.set_cb2(true, clk);
    }

    fn update_irq(&mut self, rclk: u64) {
        let level = self.ifr & self.ier & 0x7f != 0;
        if level && !self.irq {
            self.rose = Some(rclk);
        }
        self.irq = level;
    }

    fn t1(&self, rclk: u64) -> u16 {
        if rclk < self.t1reload {
            // unsigned in VICE too: one cycle before the reload it wraps to $FFFF
            self.t1reload.wrapping_sub(rclk).wrapping_sub(FULL_CYCLE_2) as u16
        } else {
            let full = self.tal + FULL_CYCLE_2;
            let partial = (rclk - self.t1reload) % full;
            (self.tal as u16).wrapping_sub(partial as u16)
        }
    }

    fn t2(&self, rclk: u64) -> u16 {
        if self.regs[ACR] & ACR_T2_COUNTPB6 != 0 {
            (self.t2ch as u16) << 8 | self.t2cl as u16
        } else {
            let t2 = self.t2zero.wrapping_sub(rclk) as u16;
            if self.t2xx00 {
                (self.t2ch as u16) << 8 | (t2 & 0xff)
            } else {
                t2
            }
        }
    }

    fn update_t1_latch(&mut self, rclk: u64) {
        if rclk >= self.t1reload {
            let full = self.tal + FULL_CYCLE_2;
            let nuf = 1 + (rclk - self.t1reload) / full;
            self.t1reload += nuf * full;
        }
        self.tal = self.regs[T1LL] as u64 + ((self.regs[T1LH] as u64) << 8);
    }

    fn schedule_t2_zero(&mut self, rclk: u64) {
        self.t2zero = rclk + self.t2cl as u64;
        self.t2xx00 = true;
        self.t2_underflow_alarm = None;
        self.t2_zero_alarm = Some(self.t2zero);
    }

    /// The clock of this chip's next timer event.
    pub fn next_alarm(&self) -> Option<u64> {
        [self.t1_alarm, self.t2_zero_alarm, self.t2_underflow_alarm].into_iter().flatten().min()
    }

    /// Fire the next timer event (VICE dispatches one alarm at a time, the earliest first;
    /// among equal clocks the order here is T1, T2 zero, T2 underflow).
    pub fn fire_next(&mut self) {
        let Some(t) = self.next_alarm() else { return };
        if self.t1_alarm == Some(t) {
            self.t1_zero_alarm(t);
        } else if self.t2_zero_alarm == Some(t) {
            self.t2_zero_alarm_fire(t);
        } else {
            self.t2_underflow(t);
        }
    }

    fn t1_zero_alarm(&mut self, rclk: u64) {
        if self.regs[ACR] & ACR_T1_FREE_RUN == 0 {
            self.t1_alarm = None;
            self.t1zero = 0;
        } else {
            let full = self.tal + FULL_CYCLE_2;
            self.t1zero += full;
            self.t1_alarm = Some(self.t1zero);
            self.t1reload += full;
        }
        self.t1_pb7 ^= 0x80;
        self.ifr |= IM_T1;
        self.update_irq(rclk + 1);
    }

    fn t2_zero_alarm_fire(&mut self, rclk: u64) {
        self.t2ch = self.t2ch.wrapping_sub(1);
        if self.t2ch == 0xff && self.t2_irq_allowed {
            self.ifr |= IM_T2;
            self.update_irq(rclk);
            self.t2_irq_allowed = false;
        }
        self.t2_zero_alarm = None;
        self.t2_underflow_alarm = Some(rclk + 1);
    }

    fn t2_underflow(&mut self, _rclk: u64) {
        // T2 low reloads from the latch only in the shift register's T2 modes (not
        // emulated: no shifting); otherwise it runs on from $FF
        let next = if self.regs[ACR] & 0x0c == 0x04 || self.regs[ACR] & 0x1c == 0x10 {
            self.t2cl = self.regs[T2CL];
            self.regs[T2CL] as u64 + FULL_CYCLE_2
        } else {
            self.t2cl = 0xff;
            if self.t2ch != 0xff {
                256
            } else {
                0
            }
        };
        if next != 0 {
            self.t2zero += next;
            self.t2xx00 = true;
            self.t2_zero_alarm = Some(self.t2zero);
        } else {
            self.t2_zero_alarm = None;
            self.t2xx00 = false;
        }
        self.t2_underflow_alarm = None;
    }

    /// `viacore_signal(VIA_SIG_CA1, edge)`: `rise` = a rising edge. `clk` = the drive's clock.
    pub fn signal_ca1<P: ViaPorts>(&mut self, p: &mut P, rise: bool, clk: u64) {
        if rise as u8 == self.regs[PCR] & 0x01 {
            // CA2 toggle mode: CA2 goes back high on the active CA1 edge
            if self.regs[PCR] & 0x0e == 0x08 && !self.ca2_out {
                self.ca2_out = true;
                p.set_ca2(true, clk);
            }
            self.ifr |= IM_CA1;
            self.update_irq(clk);
        }
    }

    fn set_cb2_output_state<P: ViaPorts>(&mut self, p: &mut P, pcr: u8, clk: u64) {
        let mode = pcr & 0xe0;
        self.cb2_out = if mode & 0x80 == 0 {
            true // input: output a 1 for whoever listens
        } else {
            mode != 0xc0
        };
        p.set_cb2(self.cb2_out, clk);
    }

    /// A CPU read at cycle `clk`. The caller has run the timer events up to `clk` if the
    /// register needs them (`needs_alarms`).
    pub fn read<P: ViaPorts>(&mut self, p: &mut P, addr: u16, clk: u64) -> u8 {
        let addr = (addr & 0xf) as usize;
        let rclk = clk;
        match addr {
            PRA | PRA_NHS => {
                if addr == PRA {
                    self.ifr &= !IM_CA1;
                    if self.regs[PCR] & 0x0a != 0x02 {
                        self.ifr &= !IM_CA2;
                    }
                    if self.regs[PCR] & 0x0c == 0x08 {
                        // CA2 handshake: low, and back high at once in pulse mode
                        self.ca2_out = false;
                        p.set_ca2(false, clk);
                        if self.regs[PCR] & 0x0e == 0x0a {
                            self.ca2_out = true;
                            p.set_ca2(true, clk);
                        }
                    }
                    if self.ier & (IM_CA1 | IM_CA2) != 0 {
                        self.update_irq(rclk);
                    }
                }
                p.read_pra(&self.regs, clk)
            }
            PRB => {
                self.ifr &= !IM_CB1;
                if self.regs[PCR] & 0xa0 != 0x20 {
                    self.ifr &= !IM_CB2;
                }
                if self.ier & (IM_CB1 | IM_CB2) != 0 {
                    self.update_irq(rclk);
                }
                let b = p.read_prb(&self.regs, clk);
                let mut b = (b & !self.regs[DDRB]) | (self.regs[PRB] & self.regs[DDRB]);
                if self.regs[ACR] & ACR_T1_PB7_USED != 0 {
                    b = (b & 0x7f) | self.t1_pb7;
                }
                b
            }
            T1CL => {
                self.ifr &= !IM_T1;
                self.update_irq(rclk);
                self.t1(rclk) as u8
            }
            T1CH => (self.t1(rclk) >> 8) as u8,
            T2CL => {
                self.ifr &= !IM_T2;
                self.update_irq(rclk);
                self.t2(rclk) as u8
            }
            T2CH => (self.t2(rclk) >> 8) as u8,
            SR => {
                if self.ifr & IM_SR != 0 {
                    self.ifr &= !IM_SR;
                    self.update_irq(rclk);
                }
                self.regs[SR]
            }
            IFR => {
                let mut t = self.ifr;
                if self.ifr & self.ier != 0 {
                    t |= 0x80;
                }
                t
            }
            IER => self.ier | 0x80,
            _ => self.regs[addr],
        }
    }

    /// Registers whose access first runs the pending timer events.
    pub fn needs_alarms(addr: u16) -> bool {
        let a = (addr & 0xf) as usize;
        a == PRB || (T1CL..=IER).contains(&a)
    }

    /// A CPU store in cycle `clk` (the cycle of the access; VICE's `rclk`).
    pub fn store<P: ViaPorts>(&mut self, p: &mut P, addr: u16, byte: u8, clk: u64) {
        let rclk = clk;
        let now = clk + 1; // VICE's *clk_ptr during a store
        let mut addr = (addr & 0xf) as usize;
        match addr {
            PRA | PRA_NHS | DDRA => {
                if addr == PRA {
                    self.ifr &= !IM_CA1;
                    if self.regs[PCR] & 0x0a != 0x02 {
                        self.ifr &= !IM_CA2;
                    }
                    if self.regs[PCR] & 0x0c == 0x08 {
                        self.ca2_out = false;
                        p.set_ca2(false, now);
                        if self.regs[PCR] & 0x0e == 0x0a {
                            self.ca2_out = true;
                            p.set_ca2(true, now);
                        }
                    }
                    if self.ier & (IM_CA1 | IM_CA2) != 0 {
                        self.update_irq(rclk);
                    }
                }
                if addr != DDRA {
                    self.regs[PRA_NHS] = byte;
                    addr = PRA;
                }
                self.regs[addr] = byte;
                let b = self.regs[PRA] | !self.regs[DDRA];
                p.store_pra(b, self.oldpa, now);
                self.oldpa = b;
            }
            PRB | DDRB => {
                if addr == PRB {
                    self.ifr &= !IM_CB1;
                    if self.regs[PCR] & 0xa0 != 0x20 {
                        self.ifr &= !IM_CB2;
                    }
                    if self.regs[PCR] & 0xc0 == 0x80 {
                        self.cb2_out = false;
                        p.set_cb2(false, now);
                        if self.regs[PCR] & 0xe0 == 0xa0 {
                            self.cb2_out = true;
                            p.set_cb2(true, now);
                        }
                    }
                    if self.ier & (IM_CB1 | IM_CB2) != 0 {
                        self.update_irq(rclk);
                    }
                }
                self.regs[addr] = byte;
                let mut b = self.regs[PRB] | !self.regs[DDRB];
                if self.regs[ACR] & ACR_T1_PB7_USED != 0 {
                    b = (b & 0x7f) | self.t1_pb7;
                }
                p.store_prb(b, self.oldpb, now);
                self.oldpb = b;
            }
            SR => {
                self.regs[SR] = byte;
                if self.ifr & IM_SR != 0 {
                    self.ifr &= !IM_SR;
                    self.update_irq(rclk);
                }
            }
            T1CL | T1LL => {
                self.regs[T1LL] = byte;
                self.update_t1_latch(rclk);
            }
            T1CH => {
                self.regs[T1LH] = byte;
                self.update_t1_latch(rclk);
                self.t1reload = rclk + 1 + self.tal + FULL_CYCLE_2;
                self.t1zero = rclk + 1 + self.tal;
                self.t1_alarm = Some(self.t1zero);
                self.t1_pb7 = 0;
                self.ifr &= !IM_T1;
                self.update_irq(rclk);
            }
            T1LH => {
                self.regs[T1LH] = byte;
                self.update_t1_latch(rclk);
                self.ifr &= !IM_T1;
                self.update_irq(rclk);
            }
            T2CL => self.regs[T2CL] = byte,
            T2CH => {
                self.regs[T2CH] = byte;
                self.t2cl = self.regs[T2CL];
                self.t2ch = byte;
                if self.regs[ACR] & ACR_T2_COUNTPB6 == 0 {
                    self.schedule_t2_zero(rclk + 1);
                }
                self.ifr &= !IM_T2;
                self.update_irq(rclk);
                self.t2_irq_allowed = true;
            }
            IFR => {
                self.ifr &= !byte;
                self.update_irq(rclk);
            }
            IER => {
                if byte & 0x80 != 0 {
                    self.ier |= byte & 0x7f;
                } else {
                    self.ier &= !byte;
                }
                self.update_irq(rclk);
            }
            ACR => {
                let old = self.regs[ACR];
                if (old ^ byte) & ACR_T1_PB7_USED != 0 && byte & ACR_T1_PB7_USED != 0 {
                    self.t1_pb7 = 0x80;
                }
                let mut startup = 0;
                let mut restart = false;
                if (old ^ byte) & ACR_T2_COUNTPB6 != 0 {
                    if byte & ACR_T2_COUNTPB6 != 0 {
                        let stop = self.t2(rclk).wrapping_sub(1);
                        self.t2cl = stop as u8;
                        self.t2ch = (stop >> 8) as u8;
                        self.t2_zero_alarm = None;
                        self.t2xx00 = false;
                    } else {
                        restart = true;
                        startup = 1;
                    }
                }
                match byte & ACR_SR_CONTROL {
                    0x00 => {
                        if self.ifr & IM_SR != 0 {
                            self.ifr &= !IM_SR;
                            self.update_irq(rclk);
                        }
                        let pcr = self.regs[PCR];
                        self.set_cb2_output_state(p, pcr, now);
                    }
                    0x04 | 0x14 | 0x10 => {
                        let old_t2_sr = old & 0x0c == 0x04 || old & 0x1c == 0x10;
                        restart = restart || (!old_t2_sr && byte & ACR_T2_COUNTPB6 == 0);
                    }
                    _ => {}
                }
                if restart && self.t2_zero_alarm.is_none() && self.t2_underflow_alarm.is_none() {
                    let cur = self.t2(rclk);
                    self.t2cl = cur as u8;
                    self.t2ch = (cur >> 8) as u8;
                    self.schedule_t2_zero(rclk + startup);
                }
                self.regs[ACR] = byte;
            }
            PCR => {
                self.ca2_out = byte & 0x0e != 0x0c; // low output; everything else is high
                p.set_ca2(self.ca2_out, now);
                if self.regs[ACR] & ACR_SR_CONTROL == 0 {
                    self.set_cb2_output_state(p, byte, now);
                }
                p.store_pcr(byte, now);
                self.regs[PCR] = byte;
            }
            _ => self.regs[addr] = byte,
        }
    }

    /// Register value without side effects (for the monitor and tests).
    pub fn peek(&self, addr: u16, clk: u64) -> u8 {
        match (addr & 0xf) as usize {
            T1CL => self.t1(clk) as u8,
            T1CH => (self.t1(clk) >> 8) as u8,
            T2CL => self.t2(clk) as u8,
            T2CH => (self.t2(clk) >> 8) as u8,
            IFR => self.ifr | if self.ifr & self.ier != 0 { 0x80 } else { 0 },
            IER => self.ier | 0x80,
            a => self.regs[a],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Pins {
        ca2: Vec<bool>,
        cb2: Vec<bool>,
        pb: Vec<u8>,
    }

    impl ViaPorts for Pins {
        fn read_pra(&mut self, regs: &[u8; 16], _: u64) -> u8 {
            regs[PRA] | !regs[DDRA]
        }
        fn read_prb(&mut self, _: &[u8; 16], _: u64) -> u8 {
            0xff
        }
        fn store_pra(&mut self, _: u8, _: u8, _: u64) {}
        fn store_prb(&mut self, b: u8, _: u8, _: u64) {
            self.pb.push(b);
        }
        fn set_ca2(&mut self, s: bool, _: u64) {
            self.ca2.push(s);
        }
        fn set_cb2(&mut self, s: bool, _: u64) {
            self.cb2.push(s);
        }
    }

    fn run_to(v: &mut Via, clk: u64) {
        while let Some(t) = v.next_alarm() {
            if t > clk {
                break;
            }
            v.fire_next();
        }
    }

    #[test]
    fn timer1_counts_down_and_flags_at_zero_plus_one() {
        let mut p = Pins::default();
        let mut v = Via::new();
        v.reset(&mut p, 0);
        v.store(&mut p, T1CL as u16, 10, 100);
        v.store(&mut p, T1CH as u16, 0, 104);
        // loaded in the cycle after the write: 10 there, 0 nine cycles later, then $FFFF
        assert_eq!(v.read(&mut p, T1CL as u16, 105), 10);
        assert_eq!(v.read(&mut p, T1CL as u16, 115), 0);
        run_to(&mut v, 115);
        assert_eq!(v.ifr & IM_T1, IM_T1);
        assert_eq!(v.read(&mut p, T1CH as u16, 116), 0xff);
        // then VICE reloads from the latch, also in one-shot mode (contrary to the data sheet)
        assert_eq!(v.read(&mut p, T1CL as u16, 117), 10);
    }

    #[test]
    fn free_running_timer1_raises_irq_every_latch_plus_two() {
        let mut p = Pins::default();
        let mut v = Via::new();
        v.reset(&mut p, 0);
        v.store(&mut p, ACR as u16, 0x40, 10);
        v.store(&mut p, IER as u16, 0xc0, 11);
        v.store(&mut p, T1CL as u16, 4, 12);
        v.store(&mut p, T1CH as u16, 0, 13);
        let mut rises = vec![];
        for clk in 14..40 {
            run_to(&mut v, clk);
            if let Some(t) = v.rose.take() {
                rises.push(t);
                v.store(&mut p, IFR as u16, IM_T1, clk);
            }
        }
        // zero at 13+1+4 = 18, the line one cycle later; then every 6 cycles
        assert_eq!(rises, vec![19, 25, 31, 37]);
    }

    #[test]
    fn pcr_drives_ca2_and_cb2() {
        let mut p = Pins::default();
        let mut v = Via::new();
        v.reset(&mut p, 0);
        v.store(&mut p, PCR as u16, 0xec, 5); // CA2 low, CB2 high
        v.store(&mut p, PCR as u16, 0xce, 6); // CA2 high, CB2 low
        assert_eq!(p.ca2, vec![true, false, true]);
        assert_eq!(p.cb2, vec![true, true, false]);
    }

    #[test]
    fn ca1_edge_sets_its_flag_by_pcr_polarity() {
        let mut p = Pins::default();
        let mut v = Via::new();
        v.reset(&mut p, 0);
        v.store(&mut p, IER as u16, 0x82, 1);
        v.signal_ca1(&mut p, true, 5); // PCR bit 0 = 0: falling edges count
        assert_eq!(v.ifr, 0);
        v.signal_ca1(&mut p, false, 6);
        assert_eq!(v.ifr, IM_CA1);
        assert!(v.irq);
        assert_eq!(v.rose, Some(6));
        v.read(&mut p, PRA as u16, 8);
        assert!(!v.irq);
    }

    #[test]
    fn timer2_one_shot_flags_once() {
        let mut p = Pins::default();
        let mut v = Via::new();
        v.reset(&mut p, 0);
        v.store(&mut p, T2CL as u16, 3, 10);
        v.store(&mut p, T2CH as u16, 0, 11);
        assert_eq!(v.read(&mut p, T2CL as u16, 12), 3);
        run_to(&mut v, 400);
        assert_eq!(v.ifr & IM_T2, IM_T2);
        v.store(&mut p, IFR as u16, IM_T2, 401);
        run_to(&mut v, 100_000);
        assert_eq!(v.ifr & IM_T2, 0, "a one-shot T2 flags only once");
    }
}
