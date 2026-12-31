//! A Commodore 1541 disk drive as VICE emulates it ("true drive emulation"): its own 6502
//! running the drive's DOS ROM, 2 KB of RAM, two 6522 VIAs (`via`), the disk turning under
//! the head (VICE's `rotation_1541_simple`, with its speed wobble, and after a write its
//! circuit simulation) and the IEC serial bus
//! to the C64 (VICE's `iecbus.c`, one drive as unit 8).
//!
//! Derived from VICE 3.10's `drive.c`, `drivecpu.c`, `drivesync.c`, `rotation.c`,
//! `via1d1541.c`, `via2d.c`, `iecbus.c` and `c64cia2.c` (Andreas Boose, Daniel Sladic,
//! Ettore Perazzoli, Andre Fachat, Teemu Rantanen, Istvan Fabian, Peter Rittwage, Marco van
//! den Heuvel; GPL-2.0-or-later, see NOTICE).
//!
//! Timing follows VICE 3.10 (x64sc with its default drive, a 1541-II): the drive's clock
//! runs at 1 MHz against the C64's 985248 Hz through VICE's 16.16 fixed-point factor; the
//! drive runs whole instructions until it has caught up with the C64, at the start of every
//! frame and whenever the C64 reads or writes the bus (CIA 2 port A), and the disk is turned
//! on at those moments and whenever the drive's program looks at it. The "byte ready"
//! signal sets the V flag lazily, when an instruction looks at V (VICE's drive CPU core
//! does the same). The drive powers on with the C64, after its reset sequence (C64 clock 6).
//! A whole LOAD is cycle for cycle what VICE does: every drive instruction fell on the
//! same C64 cycle when compared against VICE's monitor; `tests/drive.rs` pins every drive
//! interrupt of a LOAD and of a SAVE with its registers.
//!
//! The CPU is r65's real-chip core: every cycle is a bus access at the right clock, which is
//! where VICE's drive core makes its accesses that matter (the last cycles of an
//! instruction). Interrupts are taken by VICE's rule: at an instruction boundary, two
//! cycles after the line went low.
//!
//! The first time the disk turns in write mode the drive switches for good, as VICE does,
//! from the simple model to VICE's simulation of the read/write circuit at 16 MHz
//! (`rotation_1541_gcr_cycle`, `Circuit`). A .g64 or .p64 turns under that simulation from
//! the start.
//!
//! Disks can be changed while the machine runs (`Drive1541::change`), with VICE's timing:
//! about 0.6 s in which the old disk is pulled out, 0.6 s with none and 0.6 s in which the
//! new one goes in, as the drive's light barrier (the write-protect sense) sees them; until
//! the last is over nothing can be read. A disk inserted before the drive starts has no such
//! delay, in VICE either.
//!
//! Not emulated: no parallel cable, no second drive.
//! The 1541 and 1541-II differ only in their ROMs (`R65_DRIVE_ROM` picks another).
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

use crate::gcr::{self, GcrDisk, Kind};
use crate::p64;
use crate::via::{self, Via, ViaPorts};
use crate::{Bus, Mpu, INTERRUPT, OVERFLOW};

/// VICE's `sync_factor`: drive cycles per C64 cycle in 16.16 fixed point (PAL).
pub const SYNC_FACTOR: u64 = 65536 * 1_000_000 / 985_248;

const BRA_BYTE_READY: u8 = 0x02;
const BRA_MOTOR_ON: u8 = 0x04;
const ROT_SPEED_BPS: [u64; 4] = [250_000, 266_667, 285_714, 307_692];
const WOBBLE_FREQ: f64 = 75.0;
const WOBBLE_AMP: f32 = 200.0;

/// The sine of the wobble's angle (0 to a little over 2 pi). VICE takes the C library's
/// `sinf`, which differs in the last bit from system to system; this one is the same
/// everywhere (WebAssembly too), so that equal runs stay equal. `sine_is_sinf` compares the
/// wobble it gives with the C library's.
fn sine(x: f32) -> f32 {
    use std::f64::consts::{FRAC_PI_2, PI};
    let x = x as f64;
    let n = (x / PI + 0.5).floor();
    let r = x - n * PI; // -pi/2..pi/2
    debug_assert!(r.abs() <= FRAC_PI_2 + 1e-9);
    // Taylor up to r^19: the next term is below 1e-15
    let (r2, mut t, mut k) = (r * r, 0.0, 19.0);
    while k > 1.0 {
        t = (1.0 + t) * -r2 / (k * (k - 1.0));
        k -= 2.0;
    }
    let s = r + r * t;
    (if n as i64 & 1 == 0 { s } else { -s }) as f32
}
/// `BUS_READ_DELAY`: a VIA2 port read runs the read circuit this many 16 MHz cycles ahead.
const BUS_READ_DELAY: u64 = 14;

/// The drive's DOS ROM (16 KB) from `$R65_DRIVE_ROM` (a file), else the 1541-II's next to
/// the C64 ROMs (`$R65_C64_ROMS`) or in a VICE install (`c64::vice_dirs`): VICE 3.10's default drive is a 1541-II (`Drive8Type` 1542), and the ROM decides
/// the drive's timing.
pub fn find_rom() -> std::io::Result<Vec<u8>> {
    const NAME: &str = "dos1541ii-251968-03.bin";
    let sized = |p: &std::path::Path, r: Vec<u8>| {
        if r.len() == 0x4000 {
            Ok(r)
        } else {
            Err(std::io::Error::other(format!("{}: {} bytes, a 1541 ROM has 16384", p.display(), r.len())))
        }
    };
    if let Some(p) = std::env::var_os("R65_DRIVE_ROM") {
        let p = std::path::PathBuf::from(p);
        let r = crate::files::read(&p, 1 << 20, "").map_err(|e| std::io::Error::other(format!("R65_DRIVE_ROM={} (a file): {e}", p.display())))?;
        return sized(&p, r);
    }
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("R65_C64_ROMS").map(Into::into).into_iter().collect();
    dirs.extend(crate::c64::vice_dirs("DRIVES"));
    for d in &dirs {
        let p = d.join(NAME);
        if let Ok(r) = crate::files::read(&p, 1 << 20, "") {
            return sized(&p, r);
        }
    }
    Err(std::io::Error::other(format!(
        "1541-II ROM {NAME} not found in {}: install VICE with its ROMs, put it next to the C64 ROMs \
         (R65_C64_ROMS) or set R65_DRIVE_ROM to the file",
        dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ")
    )))
}

/// The serial bus, as VICE's `iecbus_t` for the C64 and unit 8. Bits are line levels,
/// 1 = high (released).
#[derive(Clone, Debug)]
pub struct Iec {
    /// The C64's outputs: bit 7 DATA, 6 CLK, 4 ATN.
    pub cpu_bus: u8,
    /// What the C64 reads: bit 7 DATA, 6 CLK (and ATN on bit 4).
    pub cpu_port: u8,
    drv_data: u8,
    drv_bus: u8,
    /// What the drive reads (VIA1 PB): bit 0 DATA, 2 CLK, 7 ATN.
    drv_port: u8,
    old_atn: u8,
}

crate::state::walk_fields!(Iec {
    cpu_bus, cpu_port, drv_data, drv_bus, drv_port, old_atn,
});

impl Iec {
    fn new() -> Self {
        Iec { cpu_bus: 0xff, cpu_port: 0xff, drv_data: 0xff, drv_bus: 0xff, drv_port: 0x85, old_atn: 0x10 }
    }

    fn update_ports(&mut self) {
        self.cpu_port = self.cpu_bus & self.drv_bus;
        self.drv_port = ((self.cpu_port >> 4) & 0x4) | (self.cpu_port >> 7) | ((self.cpu_bus << 3) & 0x80);
    }

    fn update_drv_bus(&mut self) {
        let d = self.drv_data as u32;
        self.drv_bus = (((d << 3) & 0x40) | ((d << 6) & ((!d ^ self.cpu_bus as u32) << 3) & 0x80)) as u8;
    }
}

/// The state of the read/write circuit simulation (`rotation_t`'s fields for
/// `rotation_1541_gcr`).
#[derive(Clone, Debug)]
struct Circuit {
    /// UE7's BA inputs: the speed zone (VIA2 PB5/PB6), DC = 0.
    ue7_dcba: i32,
    ue7_counter: i32,
    uf4_counter: i32,
    /// Reference cycles until a random flux reversal (no real one for 18 us).
    fr_randcount: u32,
    filter_counter: i32,
    filter_state: i32,
    filter_last_state: i32,
    write_flux: bool,
    so_delay: i32,
    cycle_index: u32,
    /// Reference cycles already simulated ahead of the CPU (a port read's bus delay).
    ref_advance: u64,
    xorshift: u32,
    /// The head's place on a .p64's track, in 16 MHz cycles.
    pulse_head: u32,
}

crate::state::walk_fields!(Circuit {
    ue7_dcba, ue7_counter, uf4_counter, fr_randcount, filter_counter, filter_state, filter_last_state,
    write_flux, so_delay, cycle_index, ref_advance, xorshift, pulse_head,
});

impl Circuit {
    fn new() -> Self {
        Circuit {
            ue7_dcba: 0,
            ue7_counter: 0,
            uf4_counter: 0,
            fr_randcount: 0,
            filter_counter: 0,
            filter_state: 0,
            filter_last_state: 0,
            write_flux: false,
            so_delay: 0,
            cycle_index: 0,
            ref_advance: 0,
            xorshift: 0x1234_abcd,
            pulse_head: 0,
        }
    }

    /// `RANDOM_nextUInt`: VICE's xorshift, the same sequence on every run.
    fn next_uint(&mut self) -> u32 {
        self.xorshift ^= self.xorshift << 13;
        self.xorshift ^= self.xorshift >> 17;
        self.xorshift ^= self.xorshift << 5;
        self.xorshift
    }
}

/// The disk and the head: VICE's `drive_t` and `rotation_t` for one drive.
#[derive(Clone, Debug)]
pub struct Mech {
    pub disk: Option<GcrDisk>,
    pub read_only: bool,
    /// 2 (track 1) .. 84.
    pub half_track: usize,
    /// Bit position on the track.
    head_offset: usize,
    track_size: usize,
    accum: u64,
    rot_last_clk: u64,
    last_read_data: u32,
    last_write_data: u8,
    bit_counter: u32,
    speed_zone: usize,
    wobble_sin: f32,
    wobble_factor: i32,
    byte_ready_active: u8,
    byte_ready_level: bool,
    byte_ready_edge: bool,
    gcr_read: u8,
    gcr_write_value: u8,
    /// 0x20 = reading, 0 = writing (VIA2 CB2).
    read_write_mode: u8,
    /// VIA2 asked for the SO pin (V flag) during the current instruction.
    so: bool,
    /// VICE's `complicated_image_loaded`: a .g64 or .p64 is in, or (until another disk is
    /// put in) the disk has turned in write mode; from then on the read/write circuit is simulated at 16 MHz (`Circuit`).
    complicated: bool,
    /// `req_ref_cycles`: 16 MHz cycles a port read asks the circuit to run ahead.
    req_ref_cycles: u64,
    c: Circuit,
    pub iec: Iec,
    pub led: bool,
    /// Drive clocks of the last change of disk, 0 = over (VICE's `detach_clk`,
    /// `attach_detach_clk`, `attach_clk`).
    detach_clk: u64,
    attach_detach_clk: u64,
    attach_clk: u64,
}

/// VICE's `DRIVE_DETACH_DELAY`, `DRIVE_ATTACH_DETACH_DELAY` and `DRIVE_ATTACH_DELAY`, in
/// drive cycles.
const DETACH_DELAY: u64 = 3 * 200_000;
const ATTACH_DETACH_DELAY: u64 = 3 * 400_000;
const ATTACH_DELAY: u64 = 3 * 600_000;

crate::state::walk_fields!(Mech {
    disk, read_only, half_track, head_offset, track_size, accum, rot_last_clk, last_read_data, last_write_data,
    bit_counter, speed_zone, wobble_sin, wobble_factor, byte_ready_active, byte_ready_level, byte_ready_edge,
    gcr_read, gcr_write_value, read_write_mode, so, complicated, req_ref_cycles, c, iec, led,
    detach_clk, attach_detach_clk, attach_clk,
});

impl Mech {
    fn new() -> Self {
        Mech {
            disk: None,
            read_only: false,
            half_track: 36,
            head_offset: 0,
            track_size: 0,
            accum: 0,
            rot_last_clk: 0,
            last_read_data: 0,
            last_write_data: 0,
            bit_counter: 0,
            speed_zone: 0,
            wobble_sin: 0.0,
            wobble_factor: 0,
            byte_ready_active: 0,
            byte_ready_level: false,
            byte_ready_edge: false,
            gcr_read: 0,
            gcr_write_value: 0,
            read_write_mode: 0x20, // VICE's drive_init: reading
            so: false,
            complicated: false,
            req_ref_cycles: 0,
            c: Circuit::new(),
            iec: Iec::new(),
            led: false,
            detach_clk: 0,
            attach_detach_clk: 0,
            attach_clk: 0,
        }
    }

    fn rotation_reset(&mut self, clk: u64) {
        self.last_read_data = 0;
        self.last_write_data = 0;
        self.bit_counter = 0;
        self.accum = 0;
        self.rot_last_clk = clk;
        let dcba = self.c.ue7_dcba;
        self.c = Circuit::new();
        self.c.ue7_dcba = dcba;
        self.req_ref_cycles = 0;
    }

    /// `rotation_speed_zone_set`.
    fn set_speed_zone(&mut self, zone: usize) {
        self.speed_zone = zone;
        self.c.ue7_dcba = (zone & 3) as i32;
    }

    /// `rotation_begins`: the motor goes on.
    fn rotation_begins(&mut self, clk: u64) {
        self.rot_last_clk = clk;
        self.c.cycle_index = 0;
    }

    /// `drive_set_half_track`.
    fn set_half_track(&mut self, num: usize) {
        let num = num.clamp(2, gcr::HALF_TRACKS);
        self.half_track = num;
        let new_size = match &self.disk {
            Some(d) => d.tracks[num - 2].len(),
            None => 0,
        };
        self.head_offset = (self.head_offset * new_size).checked_div(self.track_size).unwrap_or(0);
        self.track_size = new_size;
    }

    fn move_head(&mut self, step: i32) {
        if let Some(d) = &mut self.disk {
            d.writeback(self.half_track);
        }
        self.set_half_track((self.half_track as i32 + step).max(0) as usize);
    }

    fn do_wobble(&mut self, clk: u64) {
        let cycles = clk.wrapping_sub(self.rot_last_clk);
        let tau = 2.0 * std::f64::consts::PI;
        self.wobble_sin = (self.wobble_sin as f64 + WOBBLE_FREQ * ((cycles as f64 * tau) / 1e9)) as f32;
        if self.wobble_sin as f64 > tau {
            self.wobble_sin = (self.wobble_sin as f64 - tau) as f32;
        }
        self.wobble_factor = (0.5f32 + (sine(self.wobble_sin) * (WOBBLE_AMP * 32.0)) / 3.0) as i32;
    }

    fn track_byte(&self, i: usize) -> u32 {
        match &self.disk {
            Some(d) => d.tracks[self.half_track - 2][i] as u32,
            None => 0,
        }
    }

    /// `rotation_1541_simple`.
    fn rotate_simple(&mut self, clk: u64) {
        self.req_ref_cycles = 0;
        let mut delta = clk.wrapping_sub(self.rot_last_clk);
        self.rot_last_clk = clk;
        let mut tmp: u64 = 1_000_000;
        tmp = tmp.wrapping_add(((self.wobble_factor as i64 * 1_000_000) / 3_200_000) as u64);
        let rpmscale = tmp; // * 30000 / rpm (30000)
        let mut bits: u64 = 0;
        while delta > 0 {
            let t = delta.min(1000);
            delta -= t;
            self.accum += ROT_SPEED_BPS[self.speed_zone] * t;
            bits += self.accum / rpmscale;
            self.accum %= rpmscale;
        }
        if self.read_write_mode != 0 {
            let mut off = self.head_offset;
            let mut last = self.last_read_data << 7;
            let mut bc = self.bit_counter;
            let mut byte: u32 = if self.disk.is_some() { self.track_byte(off >> 3) << (off & 7) } else { 0 };
            for _ in 0..bits {
                byte <<= 1;
                off += 1;
                if off & 7 == 0 {
                    if off >> 3 >= self.track_size {
                        off = 0;
                    }
                    byte = if self.disk.is_some() { self.track_byte(off >> 3) } else { 0 };
                }
                last <<= 1;
                last |= byte & 0x80;
                self.last_write_data <<= 1;
                if !last & 0x1ff80 != 0 {
                    bc += 1;
                    if bc == 8 {
                        bc = 0;
                        self.gcr_read = (last >> 7) as u8;
                        self.last_write_data = self.gcr_read;
                        if self.byte_ready_active & BRA_BYTE_READY != 0 {
                            self.byte_ready_edge = true;
                            self.byte_ready_level = true;
                        }
                    }
                } else {
                    bc = 0;
                }
            }
            self.last_read_data = (last >> 7) & 0x3ff;
            self.bit_counter = bc;
            self.head_offset = off;
            if self.gcr_read == 0 {
                self.gcr_read = 0x11;
            }
        } else {
            for _ in 0..bits {
                self.last_read_data = (self.last_read_data << 1) & 0x3fe;
                if self.last_read_data & 0xf == 0 {
                    self.last_read_data |= 1;
                }
                let v = self.last_write_data & 0x80 != 0;
                self.write_next_bit(v);
                self.last_write_data <<= 1;
                self.bit_counter += 1;
                if self.bit_counter == 8 {
                    self.bit_counter = 0;
                    self.last_write_data = self.gcr_write_value;
                    if self.byte_ready_active & BRA_BYTE_READY != 0 {
                        self.byte_ready_edge = true;
                        self.byte_ready_level = true;
                    }
                }
            }
            // VICE: "TODO: only if we introduced more than two 0 bits in a row"
            self.complicated = true;
        }
    }

    /// `read_next_bit`.
    fn read_next_bit(&mut self) -> bool {
        let Some(d) = &self.disk else { return false };
        let off = self.head_offset;
        let mut next = off + 1;
        if next >= self.track_size * 8 {
            next = 0;
        }
        self.head_offset = next;
        let t = &d.tracks[self.half_track - 2];
        match t.get(off >> 3) {
            Some(b) => (b >> (!off & 7)) & 1 != 0,
            None => false, // no track here
        }
    }

    /// `rotation_1541_gcr_cycle`: the 16 MHz reference cycles since the last call, plus
    /// those a port read asked for, through the circuit.
    fn rotate_gcr_cycle(&mut self, clk: u64) {
        const ONE_ROTATION: u64 = 200_000;
        let mut cpu_cycles = clk.wrapping_sub(self.rot_last_clk);
        self.rot_last_clk = clk;
        while cpu_cycles > ONE_ROTATION * 2 {
            cpu_cycles -= ONE_ROTATION;
        }
        let mut ref_cycles = cpu_cycles << 4;
        let advance = std::mem::take(&mut self.req_ref_cycles) & 15;
        ref_cycles += advance;
        if ref_cycles > 0 {
            if ref_cycles > self.c.ref_advance {
                ref_cycles -= self.c.ref_advance;
                self.c.ref_advance = advance;
                if self.disk.as_ref().is_some_and(|d| d.kind == Kind::P64) {
                    self.rotate_p64(ref_cycles);
                } else {
                    self.rotate_gcr(ref_cycles);
                }
            } else {
                self.c.ref_advance -= ref_cycles;
            }
        }
    }

    /// `rotation_1541_gcr`: VICE's simulation of the 1541's read/write circuit (UE7, UF4,
    /// the 2.5 us flux filter, the 8+2 bit shifter, the SO delay) for `ref_cycles` cycles
    /// of the 16 MHz reference clock. Types follow VICE's (wrapping 32-bit counters).
    fn rotate_gcr(&mut self, mut ref_cycles: u64) {
        let clk_ref_per_rev: i32 = 16_000_000 / (300 / 60);
        let tmp = 30000u64 * clk_ref_per_rev as u64 / 30000; // * 30000 / rpm (30000)
        let clk_ref_per_rev = tmp as i32 + self.wobble_factor;
        let count_new_bitcell = clk_ref_per_rev as u32; // cyc_act_frv = 1
        let cyc_sum_frv = ((8 * self.track_size) as u32).max(1);
        let writing = self.read_write_mode == 0;
        while ref_cycles > 0 {
            let c = &mut self.c;
            let mut todo: u64 = 1;
            let delta = count_new_bitcell.wrapping_sub(self.accum as u32) as i32;
            if delta > 0 && (cyc_sum_frv << 1) <= delta as u32 {
                todo = (delta as u32 / cyc_sum_frv) as u64;
                todo = todo.min(ref_cycles);
                if c.ue7_counter < 16 && ((16 - c.ue7_counter) as u64) < todo {
                    todo = (16 - c.ue7_counter) as u64;
                }
                if !writing {
                    if c.filter_counter < 40 && ((40 - c.filter_counter) as u64) < todo {
                        todo = (40 - c.filter_counter) as u64;
                    }
                    if c.fr_randcount > 0 && (c.fr_randcount as u64) < todo {
                        todo = c.fr_randcount as u64;
                    }
                }
                if c.so_delay > 0 && (c.so_delay as u64) < todo {
                    todo = c.so_delay as u64;
                }
            }
            if c.so_delay != 0 {
                c.so_delay -= todo as i32;
                if c.so_delay == 0 {
                    self.byte_ready_edge = true;
                    self.byte_ready_level = true;
                }
            }
            if !writing {
                // the 2.5 us flux filter
                c.filter_counter = c.filter_counter.wrapping_add(todo as i32);
                if c.filter_counter >= 40 && c.filter_last_state != c.filter_state {
                    c.filter_last_state = c.filter_state;
                    c.ue7_counter = c.ue7_dcba;
                    c.uf4_counter = 0;
                    c.fr_randcount = ((c.next_uint() >> 16) % 31) + 289;
                } else {
                    // random flux reversals once 18 us passed since the last real one
                    c.fr_randcount = c.fr_randcount.wrapping_sub(todo as u32);
                    if c.fr_randcount == 0 {
                        c.ue7_counter = c.ue7_dcba;
                        c.uf4_counter = 0;
                        c.fr_randcount = ((c.next_uint() >> 16) % 367) + 33;
                    }
                }
            } else {
                self.accum = (self.accum as u32).wrapping_add(cyc_sum_frv.wrapping_mul(todo as u32)) as u64;
                if self.accum as u32 >= count_new_bitcell {
                    self.accum = (self.accum as u32 - count_new_bitcell) as u64;
                }
            }
            // UE7 divides the reference clock
            let c = &mut self.c;
            c.ue7_counter += todo as i32;
            if c.ue7_counter == 16 {
                c.ue7_counter = c.ue7_dcba;
                c.uf4_counter = (c.uf4_counter + 1) & 0xf;
                if c.uf4_counter & 3 == 2 {
                    // the 8+2 bit shifter; UE5 shifts in a 1 only at C2 when DC is 0
                    self.last_read_data =
                        ((self.last_read_data << 1) & 0x3fe) | (((c.uf4_counter + 0x1c) >> 4) & 1) as u32;
                    let byte_ready = if !writing {
                        c.write_flux = self.last_write_data & 0x80 != 0;
                        self.last_write_data <<= 1;
                        if self.last_read_data == 0x3ff {
                            // SYNC: reloads UE3
                            self.bit_counter = 0;
                            false
                        } else {
                            self.bit_counter += 1;
                            if self.bit_counter == 8 {
                                self.bit_counter = 0;
                                self.gcr_read = self.last_read_data as u8;
                                self.last_write_data = self.gcr_read;
                                true
                            } else {
                                false
                            }
                        }
                    } else {
                        let v = self.last_write_data & 0x80 != 0;
                        self.write_next_bit(v);
                        self.last_write_data <<= 1;
                        self.accum = cyc_sum_frv.wrapping_mul(2) as u64;
                        self.bit_counter += 1;
                        if self.bit_counter == 8 {
                            self.bit_counter = 0;
                            self.last_write_data = self.gcr_write_value;
                            true
                        } else {
                            false
                        }
                    };
                    if byte_ready && self.byte_ready_active & BRA_BYTE_READY != 0 {
                        let c = &mut self.c;
                        c.so_delay = 16 - (c.cycle_index.wrapping_add(todo as u32 - 1) & 15) as i32;
                        if c.so_delay < 10 {
                            c.so_delay += 16;
                        }
                    }
                }
            }
            if !writing {
                self.accum = (self.accum as u32).wrapping_add(cyc_sum_frv.wrapping_mul(todo as u32)) as u64;
                if self.accum as u32 >= count_new_bitcell {
                    self.accum = (self.accum as u32 - count_new_bitcell) as u64;
                    if self.read_next_bit() {
                        // reset the flux filter to a fake most ready state
                        self.c.filter_counter = 39;
                        self.c.filter_state ^= 1;
                    }
                }
            }
            self.c.cycle_index = self.c.cycle_index.wrapping_add(todo as u32);
            ref_cycles -= todo;
        }
    }

    /// `rotation_1541_p64`: the same circuit under a track of flux pulses, `ref_cycles`
    /// cycles of the 16 MHz clock long. (VICE looks for a weak pulse with a random number
    /// that stays 0: one stronger than half is always read, a weaker one never.)
    fn rotate_p64(&mut self, mut ref_cycles: u64) {
        let Some(disk) = &mut self.disk else { return };
        let pulses = &mut disk.pulses[self.half_track - 2];
        let writing = self.read_write_mode == 0;
        let c = &mut self.c;
        let mut head_write = false;
        // the next pulse, and the cycles to it (or to the end of the track)
        let mut next = pulses.partition_point(|p| p.0 <= c.pulse_head);
        let distance = |pulses: &[p64::Pulse], next: usize, head: u32| {
            (pulses.get(next).map_or(p64::TURN, |p| p.0) - head) as u64
        };
        let mut delta = distance(pulses, next, c.pulse_head);
        while ref_cycles > 0 {
            let mut todo = delta;
            if todo <= 1 {
                todo = 1;
            } else {
                todo = todo.min(ref_cycles);
                if c.ue7_counter < 16 {
                    todo = todo.min((16 - c.ue7_counter) as u64);
                }
                if !writing && c.filter_counter < 40 {
                    todo = todo.min((40 - c.filter_counter) as u64);
                }
                if !writing && c.fr_randcount > 0 {
                    todo = todo.min(c.fr_randcount as u64);
                }
                if c.so_delay > 0 {
                    todo = todo.min(c.so_delay as u64);
                }
            }
            if c.so_delay != 0 {
                c.so_delay -= todo as i32;
                if c.so_delay == 0 {
                    self.byte_ready_edge = true;
                    self.byte_ready_level = true;
                }
            }
            c.ue7_counter += todo as i32;
            if !writing {
                // the 2.5 us flux filter
                if c.filter_counter < 40 {
                    c.filter_counter += todo as i32;
                }
                if c.filter_counter >= 40 && c.filter_state != c.filter_last_state {
                    c.filter_last_state = c.filter_state;
                    c.uf4_counter = 0;
                    c.ue7_counter = c.ue7_dcba;
                    c.fr_randcount = ((c.next_uint() >> 16) % 31) + 289;
                } else {
                    c.fr_randcount = c.fr_randcount.wrapping_sub(todo as u32);
                    if c.fr_randcount == 0 {
                        c.uf4_counter = 0;
                        c.ue7_counter = c.ue7_dcba;
                        c.fr_randcount = ((c.next_uint() >> 16) % 367) + 33;
                    }
                }
            }
            if c.ue7_counter == 16 {
                c.ue7_counter = c.ue7_dcba;
                c.uf4_counter = (c.uf4_counter + 1) & 0xf;
                if c.uf4_counter & 3 == 2 {
                    self.last_read_data =
                        ((self.last_read_data << 1) & 0x3fe) | (((c.uf4_counter + 0x1c) >> 4) & 1) as u32;
                    head_write = writing && self.last_write_data & 0x80 != 0;
                    self.last_write_data <<= 1;
                    if !writing && self.last_read_data == 0x3ff {
                        self.bit_counter = 0; // SYNC
                    } else {
                        self.bit_counter += 1;
                        if self.bit_counter == 8 {
                            self.bit_counter = 0;
                            if writing {
                                self.last_write_data = self.gcr_write_value;
                            } else {
                                self.gcr_read = self.last_read_data as u8;
                                self.last_write_data = self.gcr_read;
                            }
                            if self.byte_ready_active & BRA_BYTE_READY != 0 {
                                c.so_delay = 16 - (c.cycle_index.wrapping_add(todo as u32 - 1) & 15) as i32;
                                if c.so_delay < 10 {
                                    c.so_delay += 16;
                                }
                            }
                        }
                    }
                }
            }
            delta = delta.saturating_sub(todo);
            c.pulse_head += todo as u32;
            if c.pulse_head >= p64::TURN {
                c.pulse_head -= p64::TURN;
                next = pulses.partition_point(|p| p.0 < c.pulse_head);
                delta = distance(pulses, next, c.pulse_head);
            }
            let here = pulses.get(next).is_some_and(|p| p.0 == c.pulse_head);
            if writing {
                if !head_write && here {
                    pulses.remove(next);
                } else if head_write {
                    if here {
                        pulses[next].1 = u32::MAX;
                    } else {
                        pulses.insert(next, (c.pulse_head, u32::MAX));
                    }
                    next += 1;
                    head_write = false;
                }
                delta = distance(pulses, next, c.pulse_head);
            } else if delta == 0 {
                if here {
                    if pulses[next].1 > 0x8000_0000 {
                        c.filter_state ^= 1;
                        c.filter_counter = 0;
                    }
                    next += 1;
                }
                delta = distance(pulses, next, c.pulse_head);
            }
            c.cycle_index = c.cycle_index.wrapping_add(todo as u32);
            ref_cycles -= todo;
        }
    }

    fn write_next_bit(&mut self, v: bool) {
        let Some(d) = &mut self.disk else { return };
        let off = self.head_offset;
        let mut next = off + 1;
        if next >= self.track_size * 8 {
            next = 0;
        }
        self.head_offset = next;
        if self.read_only {
            return; // the write-protect sense stops the write current
        }
        let t = &mut d.tracks[self.half_track - 2];
        if t.is_empty() {
            return; // no track here
        }
        let bit = 1 << (!off & 7);
        if v {
            t[off >> 3] |= bit;
        } else {
            t[off >> 3] &= !bit;
        }
        d.mark_dirty(self.half_track);
    }

    /// `rotation_rotate_disk`.
    pub fn rotate(&mut self, clk: u64) {
        if self.byte_ready_active & BRA_MOTOR_ON == 0 {
            self.req_ref_cycles = 0;
            return;
        }
        // never backwards: BVC/BVS/PHP rotate one or two cycles ahead before their opcode
        // fetch, and an opcode fetched from VIA 2's port rotates again at the fetch's own
        // clock (code running in $1C01); a backward step would wrap to 2^64 cycles
        let clk = clk.max(self.rot_last_clk);
        self.do_wobble(clk);
        if self.complicated {
            self.rotate_gcr_cycle(clk);
        } else {
            self.rotate_simple(clk);
        }
    }

    fn sync_found(&self) -> u8 {
        if self.read_write_mode == 0 || self.attach_clk != 0 || self.last_read_data != 0x3ff {
            0x80
        } else {
            0
        }
    }

    /// `drive_writeprotect_sense`: 0 while something covers the light barrier. A disk on its
    /// way out or in does, whether it is write-protected or not.
    fn write_protect(&mut self, clk: u64) -> u8 {
        if self.detach_clk != 0 {
            if clk - self.detach_clk < DETACH_DELAY {
                return 0;
            }
            self.detach_clk = 0;
        }
        if self.attach_detach_clk != 0 {
            if clk - self.attach_detach_clk < ATTACH_DETACH_DELAY {
                return 0x10;
            }
            self.attach_detach_clk = 0;
        }
        if self.attach_clk != 0 {
            if clk - self.attach_clk < ATTACH_DELAY {
                return 0;
            }
            self.attach_clk = 0;
        }
        if self.disk.is_some() && self.read_only { 0 } else { 0x10 }
    }
}

struct Via1Ports<'a>(&'a mut Mech);
struct Via2Ports<'a>(&'a mut Mech);

impl ViaPorts for Via1Ports<'_> {
    fn read_pra(&mut self, regs: &[u8; 16], _: u64) -> u8 {
        (regs[via::PRA] & regs[via::DDRA]) | !regs[via::DDRA]
    }
    fn read_prb(&mut self, regs: &[u8; 16], _: u64) -> u8 {
        // VICE: the latch's bits 1, 3, 4 read back where they are inputs; unit 8: id bits 0
        let t = ((regs[via::PRB] & 0x1a) | self.0.iec.drv_port) ^ 0x85;
        (regs[via::PRB] & regs[via::DDRB]) | (t & !regs[via::DDRB])
    }
    fn store_pra(&mut self, _: u8, _: u8, _: u64) {}
    fn store_prb(&mut self, byte: u8, old: u8, _: u64) {
        if byte != old {
            let iec = &mut self.0.iec;
            iec.drv_data = !byte;
            iec.update_drv_bus();
            iec.update_ports();
        }
    }
    fn set_ca2(&mut self, _: bool, _: u64) {}
    fn set_cb2(&mut self, _: bool, _: u64) {}
}

impl ViaPorts for Via2Ports<'_> {
    fn read_pra(&mut self, regs: &[u8; 16], clk: u64) -> u8 {
        let m = &mut *self.0;
        // rotation_byte_read
        if m.attach_clk == 0 {
            m.req_ref_cycles = BUS_READ_DELAY;
            m.rotate(clk);
        } else if clk - m.attach_clk < ATTACH_DELAY {
            m.gcr_read = 0;
        } else {
            m.attach_clk = 0;
        }
        m.req_ref_cycles = 0;
        m.byte_ready_level = false;
        (m.gcr_read & !regs[via::DDRA]) | (regs[via::PRA] & regs[via::DDRA])
    }
    fn read_prb(&mut self, regs: &[u8; 16], clk: u64) -> u8 {
        let m = &mut *self.0;
        m.req_ref_cycles = BUS_READ_DELAY;
        m.rotate(clk);
        m.byte_ready_level = false;
        let sync = m.sync_found(); // before the light barrier, which can end the delay
        ((sync | m.write_protect(clk) | 0x6f) & !regs[via::DDRB]) | (regs[via::PRB] & regs[via::DDRB])
    }
    fn store_pra(&mut self, byte: u8, _: u8, clk: u64) {
        let m = &mut *self.0;
        m.rotate(clk);
        m.gcr_write_value = byte;
        m.byte_ready_level = false;
    }
    fn store_prb(&mut self, byte: u8, old: u8, clk: u64) {
        let m = &mut *self.0;
        m.rotate(clk);
        m.led = byte & 8 != 0;
        let track_number = m.half_track as i32 - 2;
        let new_pos = (byte & 3) as i32;
        let old_pos = track_number & 3;
        let mut step = (new_pos - old_pos) & 3;
        if step == 3 {
            step = -1;
        }
        if byte & 4 != 0 && (step == 1 || step == -1) {
            m.move_head(step);
        }
        if (old ^ byte) & 0x60 != 0 {
            m.set_speed_zone(((byte >> 5) & 3) as usize);
        }
        if (old ^ byte) & BRA_MOTOR_ON != 0 {
            m.byte_ready_active = (m.byte_ready_active & !BRA_MOTOR_ON) | (byte & BRA_MOTOR_ON);
            if byte & BRA_MOTOR_ON != 0 {
                m.rotation_begins(clk);
            } else if m.byte_ready_edge {
                m.so = true;
                m.byte_ready_edge = false;
            }
            // VICE (bug #1083 fix): a stepper change together with the motor going on
            // steps (again)
            if new_pos != old_pos && byte & 4 != 0 {
                m.move_head(step);
            }
        }
        m.byte_ready_level = false;
    }
    fn set_ca2(&mut self, state: bool, clk: u64) {
        let m = &mut *self.0;
        let cur = m.byte_ready_active & BRA_BYTE_READY != 0;
        if state != cur {
            m.rotate(clk);
            m.byte_ready_active = (m.byte_ready_active & !BRA_BYTE_READY) | if state { BRA_BYTE_READY } else { 0 };
            if m.byte_ready_edge {
                m.so = true;
                m.byte_ready_edge = false;
            }
        }
    }
    fn set_cb2(&mut self, state: bool, clk: u64) {
        let m = &mut *self.0;
        let cur = m.read_write_mode != 0;
        if state != cur {
            m.rotate(clk);
            m.read_write_mode = if state { 0x20 } else { 0 };
        }
    }
    fn store_pcr(&mut self, _: u8, clk: u64) {
        self.0.rotate(clk);
    }
}

/// Everything of the drive except its CPU.
#[derive(Clone)]
pub struct DriveBus {
    pub ram: Box<[u8; 0x800]>,
    rom: Box<[u8; 0x4000]>,
    pub via1: Via,
    pub via2: Via,
    pub m: Mech,
    /// The drive's clock (VICE's `diskunit_clk`).
    pub clock: u64,
    last_data: u8,
    /// When the IRQ line last went low (VICE's `irq_clk`).
    irq_clk: u64,
}

crate::state::walk_fields!(DriveBus {
    ram, via1, via2, m, clock, last_data, irq_clk,
} skip {
    rom,
});

impl DriveBus {
    fn irq_line(&self) -> bool {
        self.via1.irq || self.via2.irq
    }

    fn take_rises(&mut self) {
        if let Some(t) = self.via1.rose.take() {
            self.irq_clk = t;
        }
        if let Some(t) = self.via2.rose.take() {
            self.irq_clk = t;
        }
    }

    /// Fire the timer events up to `clk` (inclusive: VICE's PROCESS_ALARMS at the start of
    /// an instruction; exclusive: `run_pending_alarms` before a register access), the
    /// earliest first across both chips.
    fn run_alarms(&mut self, clk: u64, inclusive: bool) {
        loop {
            let a = self.via1.next_alarm().unwrap_or(u64::MAX);
            let b = self.via2.next_alarm().unwrap_or(u64::MAX);
            let t = a.min(b);
            if t == u64::MAX || t > clk || (!inclusive && t == clk) {
                break;
            }
            if a <= b {
                self.via1.fire_next();
            } else {
                self.via2.fire_next();
            }
            self.take_rises();
        }
    }

    fn via_read(&mut self, addr: u16) -> u8 {
        let clk = self.clock;
        if Via::needs_alarms(addr) {
            self.run_alarms(clk, false);
        }
        let v = if addr & 0x0400 == 0 {
            self.via1.read(&mut Via1Ports(&mut self.m), addr, clk)
        } else {
            self.via2.read(&mut Via2Ports(&mut self.m), addr, clk)
        };
        self.take_rises();
        v
    }

    fn via_store(&mut self, addr: u16, v: u8) {
        let clk = self.clock;
        if Via::needs_alarms(addr) {
            self.run_alarms(clk, false);
        }
        if addr & 0x0400 == 0 {
            self.via1.store(&mut Via1Ports(&mut self.m), addr, v, clk);
        } else {
            self.via2.store(&mut Via2Ports(&mut self.m), addr, v, clk);
        }
        self.take_rises();
    }

    /// Memory without side effects.
    pub fn peek(&self, addr: u16) -> u8 {
        if addr & 0x8000 != 0 {
            return self.rom[(addr & 0x3fff) as usize];
        }
        match addr & 0x1fff {
            a @ 0..=0x7ff => self.ram[a as usize],
            a @ 0x1800..=0x1bff => self.via1.peek(a, self.clock),
            a @ 0x1c00..=0x1fff => self.via2.peek(a, self.clock),
            _ => self.last_data,
        }
    }
}

impl Bus for DriveBus {
    fn read(&mut self, addr: u16) -> u8 {
        let v = if addr & 0x8000 != 0 {
            self.rom[(addr & 0x3fff) as usize]
        } else {
            match addr & 0x1fff {
                a @ 0..=0x7ff => self.ram[a as usize],
                a @ 0x1800..=0x1fff => self.via_read(a),
                _ => self.last_data,
            }
        };
        self.last_data = v;
        self.clock += 1;
        v
    }

    fn write(&mut self, addr: u16, v: u8) {
        if addr & 0x8000 == 0 {
            match addr & 0x1fff {
                a @ 0..=0x7ff => self.ram[a as usize] = v,
                a @ 0x1800..=0x1fff => self.via_store(a, v),
                _ => {}
            }
        }
        self.last_data = v;
        self.clock += 1;
    }
}

/// Opcodes after which VICE's drive core calls `LOCAL_SET_OVERFLOW` with their result
/// (a cleared V also clears a pending byte-ready edge): CLV, ADC, SBC, BIT, ARR, RRA, ISB.
fn sets_overflow(op: u8) -> bool {
    matches!(
        op,
        0xb8 | 0x61 | 0x65 | 0x69 | 0x6d | 0x71 | 0x75 | 0x79 | 0x7d | 0xe1 | 0xe5 | 0xe9 | 0xeb | 0xed | 0xf1 | 0xf5
            | 0xf9 | 0xfd | 0x24 | 0x2c | 0x6b | 0x63 | 0x67 | 0x6f | 0x73 | 0x77 | 0x7b | 0x7f | 0xe3 | 0xe7 | 0xef
            | 0xf3 | 0xf7 | 0xfb | 0xff
    )
}

#[derive(Clone)]
pub struct Drive1541 {
    pub cpu: Mpu,
    pub bus: DriveBus,
    /// The C64 clock the drive has caught up with (VICE's `last_clk`).
    last_clk: u64,
    stop_clk: u64,
    accum: u64,
    /// Its cycles per C64 cycle (`SYNC_FACTOR`).
    sync_factor: u64,
    reset_pending: bool,
    /// The last instruction's opcode and whether it was a taken branch that stayed in its
    /// page (it delays an interrupt by a cycle); the I flag before it.
    last_op: u8,
    last_branch_delay: bool,
    i_before: u8,
    pub instructions: u64,
    /// The C64 clock the drive is catching up with right now (what VICE's monitor shows
    /// for a drive trace hit).
    target: u64,
    /// Addresses to watch, as the C64's `watch`: each instruction that starts at one adds
    /// a hit.
    pub watch: Vec<u16>,
    pub hits: Vec<DriveHit>,
    watch_bits: Vec<u64>,
    /// The `watch` that `watch_bits` was built from.
    watch_built: Vec<u16>,
    /// The disk in the drive as scripts call it, and those that lie beside it.
    name: String,
    shelf: Vec<(String, GcrDisk)>,
}

crate::state::walk_fields!(Drive1541 {
    cpu, bus, last_clk, stop_clk, accum, sync_factor, reset_pending, last_op, last_branch_delay, i_before, target,
    name, shelf,
} skip {
    watch, hits, watch_bits, watch_built,
} tools {
    instructions,
});

/// A drive instruction at a watched address: C64 clock (the one being caught up with),
/// drive clock, registers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveHit {
    pub pc: u16,
    pub main_clock: u64,
    pub clock: u64,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub p: u8,
}

impl Drive1541 {
    /// A drive that powers on with the C64 at C64 clock `main_clk`.
    pub fn new(rom: &[u8], main_clk: u64) -> Result<Self, String> {
        let rom: [u8; 0x4000] = rom.try_into().map_err(|_| format!("1541 ROM: {} bytes, expected 16384", rom.len()))?;
        let mut bus = DriveBus {
            ram: Box::new([0; 0x800]),
            rom: Box::new(rom),
            via1: Via::new(),
            via2: Via::new(),
            m: Mech::new(),
            clock: 0,
            last_data: 0,
            irq_clk: 0,
        };
        let mut cpu = Mpu::new(&mut [0u8; 0x10000]);
        cpu.real_chip = true;
        bus.clock = 0;
        Ok(Drive1541 {
            cpu,
            bus,
            last_clk: main_clk,
            stop_clk: 0,
            accum: 0,
            sync_factor: SYNC_FACTOR,
            reset_pending: true,
            last_op: 0xea,
            last_branch_delay: false,
            i_before: INTERRUPT,
            instructions: 0,
            target: main_clk,
            watch: Vec::new(),
            hits: Vec::new(),
            watch_bits: Vec::new(),
            watch_built: Vec::new(),
            name: String::new(),
            shelf: Vec::new(),
        })
    }

    /// The C64 runs at this clock (PAL's by default).
    pub(crate) fn set_c64_clock(&mut self, hz: u64) {
        self.sync_factor = 65536 * 1_000_000 / hz;
    }

    pub(crate) fn rom(&self) -> &[u8] {
        &self.bus.rom[..]
    }

    /// Put a disk in the drive.
    pub fn insert(&mut self, disk: GcrDisk) {
        self.name.clear();
        let m = &mut self.bus.m;
        m.complicated = disk.kind != Kind::D64;
        m.disk = Some(disk);
        m.track_size = 0;
        let ht = m.half_track;
        m.set_half_track(ht);
    }

    /// Lay a disk beside the drive under a name, for [`change`](Self::change). One of that
    /// name that lies there already is replaced, also by the one in the drive when that is taken
    /// out: give no disk the name ([`disk_name`](Self::disk_name)) of the one in the drive.
    pub fn shelve(&mut self, name: &str, disk: GcrDisk) {
        // by name, so that the order they came in is no part of the machine's state
        let i = self.shelf.partition_point(|(n, _)| n.as_str() < name);
        match self.shelf.get_mut(i).filter(|(n, _)| n == name) {
            Some(old) => old.1 = disk,
            None => self.shelf.insert(i, (name.to_string(), disk)),
        }
    }

    /// The name of the disk in the drive ("" for one put in with [`insert`](Self::insert)
    /// and not named since).
    pub fn disk_name(&self) -> &str {
        &self.name
    }

    /// Give the disk in the drive a name, under which a change can bring it back.
    pub fn name_disk(&mut self, name: &str) {
        self.name = name.to_string();
    }

    /// While the machine runs: take the disk out and put in the one of that name, or none.
    /// The old one goes to the shelf with what was written to it, so it is as it was left
    /// when it comes back. The drive sees it as VICE's does (the module's documentation has
    /// the delays: about 1.8 s until the new disk can be read). An error, and nothing done, if there is
    /// no disk of that name; the one that is in the drive is taken out and put in again.
    ///
    /// The drive has to have caught up with the C64 ([`execute`](Self::execute)):
    /// [`C64Bus::change_disk`](crate::c64::C64Bus::change_disk) sees to that.
    pub fn change(&mut self, name: Option<&str>) -> Result<(), String> {
        let known = |n: &str| self.shelf.iter().any(|(s, _)| s == n) || (self.bus.m.disk.is_some() && self.name == n);
        if let Some(n) = name.filter(|n| !known(n)) {
            return Err(format!("no disk {n:?} lies beside the drive"));
        }
        let clk = self.bus.clock.max(1); // 0 stands for none
        if self.bus.m.read_write_mode == 0 {
            // the head writes: what it wrote up to now belongs on the disk that leaves
            self.bus.m.rotate(self.bus.clock);
        }
        if let Some(mut d) = self.bus.m.disk.take() {
            d.writeback_all();
            let old = std::mem::take(&mut self.name);
            self.shelve(&old, d);
            self.bus.m.detach_clk = clk;
        }
        let m = &mut self.bus.m;
        m.complicated = false;
        m.track_size = 0;
        m.set_half_track(m.half_track);
        if let Some(n) = name {
            let i = self.shelf.iter().position(|(s, _)| s == n).expect("looked for above");
            let (n, d) = self.shelf.remove(i);
            self.insert(d);
            self.name = n;
            let m = &mut self.bus.m;
            m.attach_clk = clk;
            if m.detach_clk != 0 {
                m.attach_detach_clk = clk;
            }
        }
        Ok(())
    }

    /// Run the drive up to the C64's clock and let the head write what it has under way:
    /// for the end of a run, before its disks are kept.
    pub fn finish(&mut self, main_clk: u64) {
        self.execute(main_clk);
        if self.bus.m.read_write_mode == 0 {
            self.bus.m.rotate(self.bus.clock);
        }
    }

    /// Every disk there is, in the drive or beside it, with what was written to it decoded
    /// into its image: the one in the drive first, the others by name.
    pub fn disks(&mut self) -> Vec<(&str, &GcrDisk)> {
        self.disk();
        self.disk_list()
    }

    /// [`disks`](Self::disks) as they are: what was written to the one in the drive may not
    /// be in its image yet. Changes nothing, so it can be asked at any time (decoding a
    /// sector half written gives it an error byte).
    pub fn disk_list(&self) -> Vec<(&str, &GcrDisk)> {
        let inside = self.bus.m.disk.as_ref().map(|d| (self.name.as_str(), d));
        inside.into_iter().chain(self.shelf.iter().map(|(n, d)| (n.as_str(), d))).collect()
    }

    /// The disk, with what was written to it decoded into its image. A write still under way
    /// comes with [`finish`](Self::finish).
    pub fn disk(&mut self) -> Option<&GcrDisk> {
        let m = &mut self.bus.m;
        if let Some(d) = &mut m.disk {
            d.writeback_all();
        }
        m.disk.as_ref()
    }

    /// VICE's `cpu_reset` for the drive: clock 6, rotation and VIAs reset, PC from the
    /// vector.
    fn do_reset(&mut self) {
        let b = &mut self.bus;
        b.clock = 6;
        b.m.rotation_reset(6);
        b.via1.reset(&mut Via1Ports(&mut b.m), 6);
        b.via2.reset(&mut Via2Ports(&mut b.m), 6);
        b.via1.rose = None;
        b.via2.rose = None;
        b.m.led = true;
        self.cpu.pc = b.peek(0xfffc) as u16 | (b.peek(0xfffd) as u16) << 8;
        self.cpu.p |= INTERRUPT;
        self.cpu.jammed = false;
        self.reset_pending = false;
    }

    /// One iteration of VICE's drive CPU loop: timer events, an interrupt if one is due,
    /// one instruction.
    fn step(&mut self) {
        if self.reset_pending {
            self.do_reset();
        }
        let clk = self.bus.clock;
        self.bus.run_alarms(clk, true);
        if self.bus.irq_line() && !self.cpu.jammed && self.last_op != 0x00 {
            let i_flag = if matches!(self.last_op, 0x58 | 0x78 | 0x28) { self.i_before } else { self.cpu.p & INTERRUPT };
            let due = self.bus.irq_clk + 2 + self.last_branch_delay as u64;
            if i_flag == 0 && clk >= due {
                self.cpu.irq_now(&mut self.bus);
                self.last_op = 0x00; // VICE's SET_LAST_OPCODE(0)
                self.last_branch_delay = false;
                self.bus.run_alarms(self.bus.clock, true);
            }
        }
        let start = self.bus.clock;
        if !self.watch.is_empty() && self.watched(self.cpu.pc) {
            let c = &self.cpu;
            self.hits.push(DriveHit { pc: c.pc, main_clock: self.target, clock: start, a: c.a, x: c.x, y: c.y, sp: c.sp, p: c.p });
        }
        let op = self.bus.peek(self.cpu.pc);
        if matches!(op, 0x08 | 0x50 | 0x70) {
            // PHP, BVC, BVS look at the byte-ready line first: VICE's 6510core rotates
            // after PHP's two fetch cycles, and one cycle earlier for BVC/BVS
            // (`CLK_ADD(CLK, -1)` before `drivecpu_rotate()`)
            self.bus.m.rotate(start + if op == 0x08 { 2 } else { 1 });
            if std::mem::take(&mut self.bus.m.byte_ready_edge) {
                self.cpu.p |= OVERFLOW;
            }
        }
        self.i_before = self.cpu.p & INTERRUPT;
        let pc_before = self.cpu.pc;
        let op = self.cpu.step(&mut self.bus);
        if sets_overflow(op) && self.cpu.p & OVERFLOW == 0 {
            self.bus.m.rotate(self.bus.clock);
            self.bus.m.byte_ready_edge = false;
        }
        if std::mem::take(&mut self.bus.m.so) {
            self.cpu.p |= OVERFLOW;
        }
        // a taken branch within its page: 3 cycles
        self.last_branch_delay = op & 0x1f == 0x10 && self.bus.clock - start == 3 && {
            let target = self.cpu.pc;
            (target ^ pc_before.wrapping_add(2)) & 0xff00 == 0
        };
        self.last_op = op;
        self.instructions += 1;
    }

    fn watched(&mut self, pc: u16) -> bool {
        if self.watch_bits.len() != 1024 || self.watch != self.watch_built {
            self.watch_bits = vec![0; 1024];
            for &a in &self.watch {
                self.watch_bits[(a >> 6) as usize] |= 1 << (a & 63);
            }
            self.watch_built = self.watch.clone();
        }
        self.watch_bits[(pc >> 6) as usize] >> (pc & 63) & 1 != 0
    }

    /// VICE's `drivecpu_execute`: run until the drive has caught up with C64 clock
    /// `main_clk`.
    pub fn execute(&mut self, main_clk: u64) {
        self.execute_to(main_clk, main_clk);
    }

    /// `execute`, with `stamp` as the C64 clock recorded in trace hits (VICE's monitor
    /// prints `maincpu_clk`, which is one less than the target on a CIA2 write).
    fn execute_to(&mut self, main_clk: u64, stamp: u64) {
        self.target = stamp;
        let mut cycles = main_clk.saturating_sub(self.last_clk);
        while cycles != 0 {
            let t = cycles.min(0x10000);
            cycles -= t;
            self.accum += self.sync_factor * t;
            self.stop_clk += self.accum >> 16;
            self.accum &= 0xffff;
        }
        while self.bus.clock < self.stop_clk {
            self.step();
        }
        self.last_clk = main_clk;
    }

    /// At the start of every frame (VICE 3.10's `drive_vsync_hook`; VICE's development
    /// version runs the drive after every C64 instruction instead). The drive runs the same
    /// instructions either way; the disk's rotation is computed in different steps.
    pub fn vsync_hook(&mut self, main_clk: u64) {
        self.execute(main_clk);
        let c = self.bus.clock;
        self.bus.m.rotate(c);
    }

    /// The C64 reads CIA2 port A at `main_clk`: the bus lines (bit 7 DATA, 6 CLK, 4 ATN).
    pub fn iec_read(&mut self, main_clk: u64) -> u8 {
        if self.last_clk < main_clk {
            self.execute(main_clk);
        }
        self.bus.m.iec.cpu_port
    }

    /// The bus lines as the drive's last catch-up left them, without running it.
    pub fn iec_lines(&self) -> u8 {
        self.bus.m.iec.cpu_port
    }

    /// The C64 changed CIA2 port A; `pa` = PRA | !DDRA, `main_clk` = the clock of the write.
    pub fn iec_write(&mut self, pa: u8, main_clk: u64) {
        self.execute_to(main_clk + 1, main_clk);
        let data = !pa;
        let b = &mut self.bus;
        let iec = &mut b.m.iec;
        iec.cpu_bus = ((data << 2) & 0x80) | ((data << 2) & 0x40) | ((data << 1) & 0x10);
        if iec.old_atn != iec.cpu_bus & 0x10 {
            iec.old_atn = iec.cpu_bus & 0x10;
            let rise = iec.old_atn == 0; // VICE: the drive's CA1 sees ATN inverted
            let clk = b.clock;
            b.via1.signal_ca1(&mut Via1Ports(&mut b.m), rise, clk);
            b.take_rises();
        }
        let iec = &mut b.m.iec;
        iec.update_drv_bus();
        iec.update_ports();
    }

    pub fn led(&self) -> bool {
        self.bus.m.led
    }

    pub fn track(&self) -> f32 {
        self.bus.m.half_track as f32 / 2.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every angle the wobble can have, f32 by f32 (1.09 thousand million; about half a minute):
    /// `cargo test --release sine_is_sinf -- --ignored --nocapture`
    #[test]
    #[ignore = "every f32 from 0 to 2 pi"]
    fn sine_is_sinf() {
        let factor = |s: f32| (0.5f32 + (s * (WOBBLE_AMP * 32.0)) / 3.0) as i32;
        let end = (2.0 * std::f64::consts::PI) as f32;
        let (mut bits, mut factors) = (0u64, 0u64);
        for b in 0..=end.to_bits() + 1 {
            let x = f32::from_bits(b);
            let (a, c) = (sine(x), x.sin());
            bits += (a != c) as u64;
            if factor(a) != factor(c) {
                factors += 1;
                println!("angle {x:?}: {} with the C library's sine {}", factor(a), factor(c));
            }
        }
        println!("{} angles, {bits} sines and {factors} wobbles differ from the C library's", end.to_bits() + 2);
    }

    #[test]
    fn sync_factor_is_vices() {
        assert_eq!(SYNC_FACTOR, 66517);
    }

    #[test]
    fn iec_lines_combine_like_vices_bus() {
        let mut i = Iec::new();
        // C64 pulls ATN (PA bit 3 set -> data bit 3 clear)
        let data: u8 = !0x08;
        i.cpu_bus = ((data << 2) & 0x80) | ((data << 2) & 0x40) | ((data << 1) & 0x10);
        i.drv_data = !0x00; // drive releases everything, ATNA off
        i.update_drv_bus();
        i.update_ports();
        // the 1541's ATN acknowledge logic pulls DATA while ATN and ATNA differ
        assert_eq!(i.cpu_port & 0x80, 0, "DATA pulled by the ATN-acknowledge gate");
        assert_eq!(i.drv_port & 0x80, 0, "the drive sees ATN low");
    }

    #[test]
    fn port_b_reads_the_latch_where_its_outputs_are_inputs() {
        let mut m = Mech::new();
        let mut regs = [0u8; 16];
        assert_eq!(Via1Ports(&mut m).read_prb(&regs, 0) & 0x1a, 0, "PRB 0, DDRB 0 (VICE)");
        regs[via::PRB] = 0x1a;
        assert_eq!(Via1Ports(&mut m).read_prb(&regs, 0) & 0x1a, 0x1a);
    }

    #[test]
    fn a_changed_watch_address_is_the_one_watched() {
        let mut rom = vec![0xea; 0x4000]; // $C000: NOP, $C001: JMP $C000
        rom[1..4].copy_from_slice(&[0x4c, 0x00, 0xc0]);
        rom[0x3ffc..0x3ffe].copy_from_slice(&[0x00, 0xc0]);
        let mut d = Drive1541::new(&rom, 0).unwrap();
        d.watch = vec![0xc000];
        d.execute(200);
        assert!(!d.hits.is_empty() && d.hits.iter().all(|h| h.pc == 0xc000));
        d.watch[0] = 0xc001;
        d.hits.clear();
        d.execute(400);
        assert!(!d.hits.is_empty() && d.hits.iter().all(|h| h.pc == 0xc001));
    }

    /// The head writes as the disk is changed: what it wrote up to then is on the old one.
    #[test]
    fn a_write_stays_on_the_disk_it_was_for() {
        let mut d = Drive1541::new(&[0xea; 0x4000], 0).unwrap(); // NOPs: nothing asks the head
        let disk = || GcrDisk::from_d64(&vec![0; 174_848]).unwrap();
        let bytes = |g: &GcrDisk| g.tracks.clone();
        d.insert(disk());
        d.name_disk("a");
        d.shelve("b", disk());
        d.execute(1_000); // through its reset
        let m = &mut d.bus.m;
        m.byte_ready_active |= BRA_MOTOR_ON;
        (m.read_write_mode, m.gcr_write_value) = (0, 0x55);
        d.execute(5_000);
        d.change(Some("b")).unwrap();
        d.bus.m.rotate(d.bus.clock);
        let was = bytes(&disk());
        assert!(bytes(&d.shelf[0].1) != was, "nothing was written");
        assert!(bytes(d.bus.m.disk.as_ref().unwrap()) == was, "it is on the new disk");
        // and at the end of a run
        let was = bytes(d.disk().unwrap());
        d.finish(6_000);
        assert!(bytes(d.disk().unwrap()) != was, "what the head was writing is missing");
    }

    #[test]
    fn rotation_never_runs_backwards() {
        // BVC/BVS/PHP rotate ahead of their opcode fetch; a fetch from $1C01 then
        // asks for an earlier clock, which must not wrap to 2^64 cycles of rotation
        let mut m = Mech::new();
        m.byte_ready_active |= BRA_MOTOR_ON;
        m.rotate(100);
        m.rotate(99);
        assert_eq!(m.rot_last_clk, 100);
    }

    /// A disk on track 1 as a .d64, the .g64 of its tracks and the .p64 of their one-bits.
    fn three_images() -> [GcrDisk; 3] {
        let mut img = gcr::format_d64(b"T", *b"AB");
        for (i, b) in img[..21 * 256].iter_mut().enumerate() {
            *b = (i * 11 + i / 256) as u8;
        }
        let d = GcrDisk::from_d64(&img).unwrap();
        let bits = d.tracks[0].iter().flat_map(|b| (0..8).rev().map(move |k| b >> k & 1));
        let pulses = bits.enumerate().filter(|b| b.1 != 0).map(|(i, _)| ((i as u64 * p64::TURN as u64 / (7692 * 8)) as u32, u32::MAX)).collect();
        let g = GcrDisk::from_image(&gcr::tests::g64(&d, 2)).unwrap();
        let p = GcrDisk::from_image(&p64::tests::p64(&[(2, pulses)])).unwrap();
        [d, g, p]
    }

    fn reads(disk: GcrDisk) -> Drive1541 {
        let mut d = Drive1541::new(&[0xea; 0x4000], 0).unwrap();
        d.insert(disk);
        let m = &mut d.bus.m;
        m.set_half_track(2);
        m.set_speed_zone(3);
        m.byte_ready_active = BRA_MOTOR_ON | BRA_BYTE_READY;
        d
    }

    /// The bytes that come under the head in `cycles` cycles from `clk` on.
    fn under_the_head(m: &mut Mech, clk: &mut u64, cycles: u64) -> Vec<u8> {
        let mut out = vec![];
        for _ in 0..cycles {
            *clk += 1;
            m.rotate(*clk);
            if std::mem::take(&mut m.byte_ready_edge) {
                out.push(m.gcr_read);
            }
        }
        out
    }

    #[test]
    fn the_head_reads_the_same_blocks_from_all_three_kinds_of_image() {
        let track = three_images()[0].tracks[0].repeat(2);
        // what follows each sync: header, data, header ...
        let blocks: Vec<&[u8]> = (0..7692)
            .filter(|&i| track[i..].starts_with(&[0xff; 5]))
            .map(|i| &track[i + 5..][..if track[i + 5] == 0x52 { 10 } else { 325 }])
            .collect();
        assert_eq!(blocks.len(), 42);
        for disk in three_images() {
            let kind = disk.kind;
            let mut d = reads(disk);
            assert_eq!(d.bus.m.complicated, kind != Kind::D64);
            let raw = under_the_head(&mut d.bus.m, &mut 0, 450_000);
            for (i, b) in blocks.iter().enumerate() {
                assert!(raw.windows(b.len()).any(|w| w == *b), "{kind:?}: block {i}");
            }
        }
    }

    #[test]
    fn a_weak_pulse_is_not_read() {
        let [_, _, mut p] = three_images();
        for pulse in &mut p.pulses[0] {
            pulse.1 = 0x8000_0000;
        }
        let got = under_the_head(&mut reads(p).bus.m, &mut 0, 200_000);
        let [_, _, empty] = three_images().map(|mut d| {
            d.pulses.iter_mut().for_each(Vec::clear);
            d
        });
        assert_eq!(got, under_the_head(&mut reads(empty).bus.m, &mut 0, 200_000), "as from an empty track");
    }

    #[test]
    fn what_the_head_writes_it_reads_again() {
        for disk in three_images() {
            let kind = disk.kind;
            let mut d = reads(disk);
            let (m, mut clk) = (&mut d.bus.m, 0);
            under_the_head(m, &mut clk, 1000);
            m.read_write_mode = 0;
            m.gcr_write_value = 0x55;
            under_the_head(m, &mut clk, 210_000);
            m.read_write_mode = 0x20;
            under_the_head(m, &mut clk, 100);
            let got = under_the_head(m, &mut clk, 150_000);
            assert!(got.len() > 5000, "{kind:?}: {} bytes", got.len());
            let other = got.iter().filter(|b| !matches!(b, 0x55 | 0xaa)).count();
            assert!(other <= 2, "{kind:?}: {other} other bytes, where the writing began and ended");
        }
    }

    #[test]
    fn a_plain_disk_after_a_g64_is_read_the_simple_way_again() {
        let [d64, g64, _] = three_images();
        let mut d = reads(g64);
        assert!(d.bus.m.complicated);
        d.insert(d64);
        assert!(!d.bus.m.complicated);
    }
}
