//! A small C64 around the r65 CPU, for fast, repeatable headless runs of C64 programs.
//!
//! Parts follow VICE 3.10 (GPL-2.0-or-later; see NOTICE): the bus timing of x64sc's
//! `c64cpusc.c` (Hannu Nuotio), the C64C glue logic of `c64gluelogic.c` (Hannu Nuotio), the
//! RAM under the CPU port of `c64mem.c`, and the VIC's fetches of `vicii-cycle.c`,
//! `vicii-fetch.c` and `vicii-phi1.c` (Hannu Nuotio, Daniel Kahlin, Andreas Boose, Ettore
//! Perazzoli), the time-of-day clocks of `ciacore.c` (Andre Fachat, Ettore Perazzoli, Andreas
//! Boose, Alexander Bluhm, Olaf Seibert), the disk autostart of `autostart.c` (Teemu
//! Rantanen, Ettore Perazzoli, Andre Fachat, Andreas Boose, Thomas Bretz, groepaz) and the
//! keyboard queue of `kbdbuf.c` (Ettore Perazzoli, Andre Fachat, Andreas Boose).
//!
//! What it has: 64 KB RAM, ROM/IO banking through $00/$01 (a write there stores the
//! VIC's byte of that cycle into the RAM under the port), the real KERNAL/BASIC/character
//! ROMs (read at run time, e.g. from the VICE install), both CIAs as 8521 or 6526 (timers
//! on Lorenz's delay-stage model, PB6/PB7 output, interrupts, keyboard matrix in both
//! directions, joysticks), the VIC (8565 or 6569, as VICE's x64sc draws them), the SID's registers
//! and envelopes (`crate::sid`; $D41B and $D41C read voice 3's waveform and envelope),
//! colour RAM, and a 1541 when one is attached (`crate::drive1541`).
//!
//! The picture is VICE's, cycle for cycle (`crate::vicdraw`): every g-access is made in
//! its own cycle with the registers and bank of that cycle, sprite pointers and data in
//! theirs (sprites 3-7 early in the next line), and every VIC register write is kept with
//! its cycle and replayed by the draw pipeline (border flip-flops, 8565 grey dot, sprite
//! crunch, late badlines, idle state). The fetches are made lazily (`vic_catch_up`) before
//! anything that could change what they read. The C64C's glue chip shows bank 3 for one
//! cycle between banks 1 and 2. Random programs that write VIC registers mid-line
//! (tools/vic-stress.py) and several games match VICE's screenshots pixel for pixel.
//!
//! Time is kept per cycle, calibrated against VICE 3.10 (tests/vice_timing.rs). With the
//! real-chip core (`Mpu::real_chip`, c64run's default) every CPU access is one bus cycle
//! (`C64Bus::cpu_access`): the VIC stops the CPU for badlines and sprite fetches (write
//! cycles go through), also for badlines a $D011 write begins in mid-line and sprites
//! switched on in the chip's cycle 55 or 56; the CIAs run lazily up to each access and
//! stop at every change of their interrupt lines; interrupts and NMIs are taken by the
//! chip's rule (`C64::step`). Lorenz's test suite passes on both CIA chips
//! (tests/lorenz.rs). With the py65 core an instruction's cycles pass after it, as reads
//! (`tick`).
//!
//! The CIAs' time-of-day clocks follow VICE (`Tod`). RAM powers up with VICE's pattern,
//! and VICE's random numbers (flipped RAM bits, TOD jitter, the leak time of floating
//! port bits) are drawn as `x64sc -seed N` draws them (`crate::vicerand`; seed 1 unless
//! `C64::with_seed`). Of the CIAs' serial port only sending exists (nothing is connected to
//! it), and the light pen is what CIA 1's port B does with its line. The VIC can
//! be the older 6569 (`set_old_vic`) and the machine an American one (`set_video`), and a
//! cartridge (`crate::cart`) or a memory expansion (also `crate::reu`) can sit in its port.
//! What it does not have: CNT counting and FLAG, tape, freeze buttons and the C64's
//! discrete glue logic. The SID's sound (`c64run --wav`) is VICE's sample for sample
//! (`r65::sidsound`). VICE remains the final judge for how a game looks and sounds; this
//! is for fast, repeatable runs and checks.
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

use crate::drive1541::Drive1541;
use crate::cart::Cart;
use crate::reu::{Reu, Start};
use crate::sid::Sid;
use crate::vicerand::ViceRand;
use crate::vicdraw::{Border, Draw, LineRec, EMPTY_LINE};
use crate::{tables, Bus, Mpu, INTERRUPT};

/// One SID register write: when (C64 clock, VIC frame, raster line and cycle in it),
/// which register ($D400 + `reg`) and what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidWrite {
    pub clock: u64,
    pub frame: u64,
    pub line: u16,
    pub cycle: u8,
    pub reg: u8,
    pub value: u8,
}
use std::path::Path;

pub const CYCLES_PER_LINE: u64 = 63;
pub const LINES_PER_FRAME: u16 = 312;
pub const CYCLES_PER_FRAME: u64 = CYCLES_PER_LINE * LINES_PER_FRAME as u64;
/// The clock before which typed keys stay queued: one second, VICE's wait for the KERNAL
/// to set up its keyboard buffer (`kbdbuf_init`, `KBDBUF_ALARM_DELAY`).
pub const KEYS_FROM: u64 = 985_248;
/// VICE's autostart waits this long (3 s of C64 time) before it injects a program.
pub const VICE_AUTOSTART_DELAY: u64 = 2_955_744;
/// PAL CPU clock.
pub const CLOCK_HZ: f64 = 985_248.0;

/// Where the machine was made for ([`C64Bus::set_video`]): its VIC's line and frame, its
/// clock, the mains. The constants above are PAL's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Video {
    /// 8565 (or 6569): 312 lines of 63 cycles.
    #[default]
    Pal = 0,
    /// The first American C64s, 6567R56A: 262 lines of 64 cycles.
    OldNtsc = 1,
    /// 8562 (or 6567R8): 263 lines of 65 cycles.
    Ntsc = 2,
}

crate::state::walk_enum!(Video { Pal, OldNtsc, Ntsc });

impl Video {
    #[inline(always)]
    pub const fn cycles_per_line(self) -> u64 {
        CYCLES_PER_LINE + self as u64
    }

    #[inline(always)]
    pub const fn lines_per_frame(self) -> u16 {
        match self {
            Video::Pal => LINES_PER_FRAME,
            Video::OldNtsc => 262,
            Video::Ntsc => 263,
        }
    }

    pub const fn cycles_per_frame(self) -> u64 {
        self.cycles_per_line() * self.lines_per_frame() as u64
    }

    /// CPU cycles per second.
    pub const fn clock_hz(self) -> u64 {
        if self as u8 == 0 { KEYS_FROM } else { 1_022_730 }
    }

    /// The mains' frequency, which drives the time-of-day clocks.
    pub const fn mains_hz(self) -> u64 {
        if self as u8 == 0 { 50 } else { 60 }
    }

    /// The raster line at the top of the picture (as VICE shows it).
    pub const fn first_line(self) -> u16 {
        if self as u8 == 0 { FIRST_LINE as u16 } else { 28 }
    }

    /// The picture's height; its width is `PIC_W`. NTSC's lowest lines are the first of
    /// the next frame.
    pub const fn picture_height(self) -> usize {
        if self as u8 == 0 { PIC_H } else { 247 }
    }

    /// The cycle (counted from 0) of sprite 0's pointer fetch: the American chips do
    /// everything about sprites a cycle later.
    #[inline(always)]
    pub(crate) const fn sprite_fetch(self) -> u64 {
        if self as u8 == 0 { 57 } else { 58 }
    }

    /// The cycle (counted from 0) of the first of the two in which sprite fetching is
    /// decided: the chip's cycle 55 (PAL) or 56.
    #[inline(always)]
    const fn sprite_check(self) -> u64 {
        self.sprite_fetch() - 3
    }

    /// The cycle (counted from 0) that decides which sprites are displayed.
    #[inline(always)]
    pub(crate) const fn display_check(self) -> u64 {
        if self as u8 == 2 { 58 } else { 57 }
    }

    /// How many sprites have all their data before the line ends.
    #[inline(always)]
    pub(crate) const fn late_sprites(self) -> usize {
        if self as u8 == 2 { 3 } else { 2 }
    }
}

/// KERNAL, BASIC and character ROM images (sizes checked).
#[derive(Clone)]
pub struct Roms {
    kernal: Box<[u8; 8192]>,
    basic: Box<[u8; 8192]>,
    chargen: Box<[u8; 4096]>,
}

impl Roms {
    pub fn new(kernal: &[u8], basic: &[u8], chargen: &[u8]) -> Result<Self, String> {
        let k: [u8; 8192] = kernal.try_into().map_err(|_| format!("KERNAL: {} bytes, expected 8192", kernal.len()))?;
        let b: [u8; 8192] = basic.try_into().map_err(|_| format!("BASIC: {} bytes, expected 8192", basic.len()))?;
        let c: [u8; 4096] =
            chargen.try_into().map_err(|_| format!("character ROM: {} bytes, expected 4096", chargen.len()))?;
        Ok(Roms { kernal: Box::new(k), basic: Box::new(b), chargen: Box::new(c) })
    }

    pub fn from_dir(dir: &Path) -> std::io::Result<Self> {
        let rd = |n: &str| crate::files::read(&dir.join(n), 1 << 20, "");
        Self::new(&rd("kernal-901227-03.bin")?, &rd("basic-901226-01.bin")?, &rd("chargen-901225-01.bin")?)
            .map_err(std::io::Error::other)
    }

    /// `$R65_C64_ROMS` (a folder), else a VICE install (`vice_dirs`, its `C64` folder).
    pub fn find() -> std::io::Result<Self> {
        if let Some(d) = std::env::var_os("R65_C64_ROMS") {
            let d = Path::new(&d);
            return Self::from_dir(d)
                .map_err(|e| std::io::Error::other(format!("R65_C64_ROMS={}: {e} ({ROM_FILES})", d.display())));
        }
        let dirs = vice_dirs("C64");
        for d in &dirs {
            if let Ok(r) = Self::from_dir(d) {
                return Ok(r);
            }
        }
        Err(std::io::Error::other(format!(
            "C64 ROMs not found ({ROM_FILES}) in {}: install VICE with its ROMs (Debian's and Ubuntu's \
             vice package has none) or set R65_C64_ROMS to a folder that holds them",
            dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", ")
        )))
    }
}

/// The ROM files r65 reads (VICE's names): C64 (`R65_C64_ROMS`) and 1541-II (`R65_DRIVE_ROM`).
pub const ROM_FILES: &str =
    "kernal-901227-03.bin, basic-901226-01.bin, chargen-901225-01.bin; 1541: dos1541ii-251968-03.bin";

/// Where VICE keeps its ROMs, the folder `sub` (C64, DRIVES) of: Homebrew's VICE, the
/// system's (`/usr/share/vice`, `/usr/lib/vice`, `/usr/local/share/vice`), and the
/// user's own (`~/.local/share/vice`, where VICE looks for ROMs a package left out).
pub fn vice_dirs(sub: &str) -> Vec<std::path::PathBuf> {
    let mut bases: Vec<std::path::PathBuf> = [
        "/opt/homebrew/opt/vice/share/vice",
        "/usr/local/opt/vice/share/vice",
        "/usr/share/vice",
        "/usr/lib/vice",
        "/usr/local/share/vice",
    ]
    .iter()
    .map(std::path::PathBuf::from)
    .collect();
    if let Some(h) = std::env::var_os("HOME") {
        bases.push(Path::new(&h).join(".local/share/vice"));
    }
    bases.into_iter().map(|b| b.join(sub)).collect()
}

// ---------------------------------------------------------------- CIA (6526)

/// A CIA after Wolfgang Lorenz's "A Software Model of the CIA6526": what a write starts
/// does not happen at once but moves through a few cycles of delay first (`delay`, one
/// bit per stage, shifted every cycle; `feed` holds the bits that are fed in again every
/// cycle, such as "the timer is running"). Two chips: the 8521 of the C64C, which is
/// what VICE's default machine has and the default here, and the older 6526 (`old`),
/// whose interrupt comes one cycle later.
/// CNT and SP are not connected to anything: as inputs they stay high and have no edges.
/// As an output (CRA bit 6) the serial port shifts a byte out with timer A, and ICR bit 3
/// tells when it is done (`sdr_step`, as VICE's `ciacore_intsdr`). The time-of-day clock is VICE's (`Tod`).
#[derive(Default, Clone)]
struct Cia {
    pra: u8,
    prb: u8,
    ddra: u8,
    ddrb: u8,
    ta: u16,
    ta_latch: u16,
    tb: u16,
    tb_latch: u16,
    cra: u8,
    crb: u8,
    icr_mask: u8,
    /// What the ICR shows, bit 7 included.
    icr_data: u8,
    /// The sources that fired since the last `icr_cycle`, the ones a read has acknowledged
    /// but that still show for a cycle (8521), and the way there (`D7_*`, `CLEAR_*`, `READ_*`).
    icr_new: u8,
    icr_ack: u8,
    icr_stages: u32,
    /// The 6526's timer B bug: an underflow right after a read of the ICR is not reported.
    tb_lost: bool,
    /// The interrupt line: low one cycle (6526: two) after an enabled source fires, kept
    /// even if the mask is cleared afterwards, released only by reading the ICR.
    ir: bool,
    /// The older chip, the 6526.
    old: bool,
    /// The line's level at the end of the last cycle (a read releases `ir` at once; the
    /// pin goes high only when a cycle has passed): an NMI edge needs it high before.
    pin_low: bool,
    /// The ICR was read in the cycle that runs next.
    icr_read: bool,
    delay: u32,
    feed: u32,
    /// Timer output on PB6 (timer A) and PB7 (timer B): the level, and the toggle
    /// flip-flops behind it.
    pb67_out: u8,
    pb67_toggle: u8,
    /// The serial data register: what was last written.
    sdr: u8,
    /// The byte on its way out (its next bit is bit 8), the half bits left, whether `sdr`
    /// holds one more byte to send.
    shifter: u16,
    half_bits: u8,
    sdr_full: bool,
    /// CNT as an output, and what is about to happen to it (`CNT_*`, `SDR_*`), with the
    /// level's last four cycles.
    cnt_out: bool,
    sdr_stages: u32,
    /// `sdr_step` has something to do every cycle.
    sdr_busy: bool,
    sdr_finish: bool,
    tod: Tod,
}

crate::state::walk_fields!(Cia {
    pra, prb, ddra, ddrb, ta, ta_latch, tb, tb_latch, cra, crb, icr_mask, icr_data, icr_new, icr_ack,
    icr_stages, tb_lost, ir, old, pin_low, icr_read,
    delay, feed, pb67_out, pb67_toggle, sdr, shifter, half_bits, sdr_full, cnt_out, sdr_stages, sdr_busy,
    sdr_finish, tod,
});

/// VICE resets the CIAs at clock 6 (after the CPU's reset cycles); the first mains tick
/// comes one tick later.
const TOD_RESET_CLOCK: u64 = 6;

/// A CIA's time-of-day clock as VICE 3.10 runs it (`ciacore_inttod`): a mains tick every
/// 1/50 s (NTSC: 1/60 s), kept on the machine's cycles per second; a 3-bit ring counter divides 5 (CRA bit 7
/// set) or 6 ticks into a tenth; BCD tenths, seconds, minutes, hours with AM/PM. Writing
/// the hours stops the clock, writing the tenths starts it; reading the hours latches what
/// the CPU sees, reading the tenths releases it; with CRB bit 7 set the writes go to the
/// alarm, whose match sets ICR bit 2. Powers up stopped at 01:00:00.0. VICE jitters each
/// tick by 0-3 cycles at random (`TODRANDOM`), drawn from its shared generator
/// (`crate::vicerand`): with the same seed the ticks come at the same cycles as in
/// `x64sc -seed N`.
#[derive(Clone)]
struct Tod {
    /// Tenths, seconds, minutes, hours (BCD, bit 7 of the hours = PM).
    regs: [u8; 4],
    alarm: [u8; 4],
    latch: [u8; 4],
    latched: bool,
    stopped: bool,
    tick_counter: u8,
    /// The clock of the next mains tick.
    next: u64,
    power_tickcounter: u64,
    power_ticks: u64,
    /// The tick fell into cycles the VIC took from a reading CPU: VICE handles its alarms
    /// only when the CPU reads again (`maincpu_steal_cycles` after `vicii_steal_cycles`),
    /// at this clock, and counts the next tick from there.
    deferred: Option<u64>,
    /// CPU cycles per second, mains ticks per second.
    second: u64,
    mains: u64,
}

crate::state::walk_fields!(Tod {
    second, mains, regs, alarm, latch, latched, stopped, tick_counter, next, power_tickcounter, power_ticks, deferred,
});

impl Default for Tod {
    fn default() -> Self {
        Tod::new(Video::Pal)
    }
}

impl Tod {
    fn new(video: Video) -> Self {
        let (second, mains) = (video.clock_hz(), video.mains_hz());
        let regs = [0, 0, 0, 1];
        Tod {
            regs,
            alarm: [0; 4],
            latch: regs,
            latched: false,
            stopped: true,
            tick_counter: 0,
            next: TOD_RESET_CLOCK + second / mains,
            power_tickcounter: 0,
            power_ticks: 0,
            deferred: None,
            second,
            mains,
        }
    }

    /// The mains tick due at `now` (= `next`): schedules the next one and, every 5th or 6th
    /// tick while running, counts a tenth. Returns whether the time now matches the alarm.
    fn tick(&mut self, now: u64, fifty_hz: bool, rng: &mut ViceRand) -> bool {
        let mut ticks = self.second / self.mains;
        let ideal = self.power_tickcounter * self.second / self.mains;
        if self.power_ticks < ideal {
            ticks += rng.unsigned(0, 3) as u64;
        } else if self.power_ticks > ideal {
            ticks -= rng.unsigned(0, 3) as u64;
        }
        self.power_tickcounter += 1;
        if self.power_tickcounter >= self.mains {
            ticks = self.second - self.power_ticks;
            self.power_tickcounter = 0;
            self.power_ticks = 0;
        } else {
            self.power_ticks += ticks;
        }
        self.next = now + ticks;
        if self.stopped {
            return false;
        }
        // the ring counter matches at "4" (50 Hz) or "5" (60 Hz); the tenth counts one tick later
        if self.tick_counter != if fifty_hz { 4 } else { 5 } {
            self.tick_counter += 1;
            if self.tick_counter > 5 {
                self.tick_counter = 0;
            }
            return false;
        }
        self.tick_counter = 0;
        let [ten, sec, min, hr] = self.regs;
        let mut ts = ten & 0x0f;
        let (mut sl, mut sh) = (sec & 0x0f, (sec >> 4) & 7);
        let (mut ml, mut mh) = (min & 0x0f, (min >> 4) & 7);
        let (mut hl, mut hh, mut pm) = (hr & 0x0f, (hr >> 4) & 1, hr & 0x80);
        ts = (ts + 1) & 0x0f;
        if ts == 10 {
            ts = 0;
            sl = (sl + 1) & 0x0f;
            if sl == 10 {
                sl = 0;
                sh = (sh + 1) & 7;
                if sh == 6 {
                    sh = 0;
                    ml = (ml + 1) & 0x0f;
                    if ml == 10 {
                        ml = 0;
                        mh = (mh + 1) & 7;
                        if mh == 6 {
                            mh = 0;
                            // 09:59:59 -> 10:00:00, 12:59:59 -> 01:00:00
                            if (hh == 1 && hl == 2) || (hh == 0 && hl == 9) {
                                hl = hh;
                                hh ^= 1;
                            } else {
                                hl = (hl + 1) & 0x0f;
                                if hh == 1 && hl == 2 {
                                    pm ^= 0x80; // AM/PM flips on reaching 12
                                }
                            }
                        }
                    }
                }
            }
        }
        self.regs = [ts, sl | sh << 4, ml | mh << 4, hl | hh << 4 | pm];
        self.regs == self.alarm
    }

    /// A CPU read of $x8-$xB (`reg` 0-3).
    fn read(&mut self, reg: usize) -> u8 {
        if !self.latched {
            self.latch = self.regs;
        }
        match reg {
            0 => self.latched = false,
            3 => self.latched = true,
            _ => {}
        }
        self.latch[reg]
    }

    /// A CPU write of $x8-$xB (`reg` 0-3); `crb` decides time or alarm. Returns whether the
    /// time now matches the alarm (after a change).
    fn write(&mut self, reg: usize, v: u8, crb: u8) -> bool {
        let v = match reg {
            0 => v & 0x0f,
            1 | 2 => v & 0x7f,
            _ => {
                let mut v = v & 0x9f;
                // writing 12 into the time (not the alarm) flips AM/PM
                if v & 0x1f == 0x12 && crb & 0x80 == 0 {
                    v ^= 0x80;
                }
                v
            }
        };
        let changed = if crb & 0x80 != 0 {
            std::mem::replace(&mut self.alarm[reg], v) != v
        } else {
            if reg == 0 && self.stopped {
                self.tick_counter = 0;
                self.stopped = false;
            }
            if reg == 3 {
                self.stopped = true;
            }
            std::mem::replace(&mut self.regs[reg], v) != v
        };
        changed && self.regs == self.alarm
    }
}

// The stages of `Cia::delay`. COUNT: the timer counts when the bit has reached stage 3.
// LOAD: the latch goes into the timer at stage 1. INT: the line falls at stage 1.
const COUNT_A0: u32 = 1 << 0;
const COUNT_A1: u32 = 1 << 1;
const COUNT_A2: u32 = 1 << 2;
const COUNT_A3: u32 = 1 << 3;
const COUNT_B0: u32 = 1 << 4;
const COUNT_B1: u32 = 1 << 5;
const COUNT_B2: u32 = 1 << 6;
const COUNT_B3: u32 = 1 << 7;
const LOAD_A0: u32 = 1 << 8;
const LOAD_A1: u32 = 1 << 9;
const LOAD_A2: u32 = 1 << 10;
const LOAD_B0: u32 = 1 << 11;
const LOAD_B1: u32 = 1 << 12;
const LOAD_B2: u32 = 1 << 13;
const PB6_LOW0: u32 = 1 << 14;
const PB6_LOW1: u32 = 1 << 15;
const PB7_LOW0: u32 = 1 << 16;
const PB7_LOW1: u32 = 1 << 17;
/// What a CIA cycle did to its interrupt line: it went low, it went high (released after a
/// read), it fell from high (an edge, for the NMI; a low line that stays low through a
/// read and a new interrupt makes none).
const LINE_LOW: u8 = 1;
const LINE_HIGH: u8 = 2;
const LINE_EDGE: u8 = 4;
const INT_OLD: u32 = 1 << 18; // the 6526 starts one stage further back
const INT0: u32 = 1 << 19;
const INT1: u32 = 1 << 20;
const ONESHOT_A0: u32 = 1 << 21;
const ONESHOT_B0: u32 = 1 << 22;
const ACK0: u32 = 1 << 23; // an ICR read releases the line that falls in the same cycle one cycle later
const ACK1: u32 = 1 << 24;
/// After a shift: the first stage of every group has to come from `feed`, not from the
/// group below.
const DELAY_MASK: u32 = !(1 << 25
    | ACK0
    | COUNT_A0
    | COUNT_B0
    | LOAD_A0
    | LOAD_B0
    | PB6_LOW0
    | PB7_LOW0
    | INT_OLD
    | ONESHOT_A0
    | ONESHOT_B0);

// The stages of `Cia::icr_stages`, one step up every cycle.
const D7_SET1: u32 = 1 << 0;
const D7_SET0: u32 = 1 << 1; // bit 7 shows from the next cycle on
const CLEAR1: u32 = 1 << 4;
const CLEAR0: u32 = 1 << 5; // what a read has acknowledged goes
const CLEAR_1: u32 = 1 << 6;
const READ0: u32 = 1 << 8;
const READ1: u32 = 1 << 9; // the ICR was read in the last cycle
const ICR_STAGES: u32 = D7_SET0 | CLEAR0 | CLEAR_1 | READ1;

// The stages of `Cia::sdr_stages`: CNT toggles (or, its clock being too fast, does not),
// the interrupt, CNT's history, `sdr` goes to the shifter.
const CNT_TOGGLE1: u32 = 1 << 1;
const CNT_TOGGLE0: u32 = 1 << 2;
const CNT_TOGGLES: u32 = 0x0f;
const CNT_MISS1: u32 = 1 << 5;
const CNT_MISS0: u32 = 1 << 6;
const CNT_MISSES: u32 = 0xf0;
const SDR_IRQ2: u32 = 1 << 9;
const SDR_IRQ0: u32 = 1 << 11;
const CNT_WAS0: u32 = 1 << 12;
const CNT_WAS1: u32 = 1 << 13;
const CNT_WAS2: u32 = 1 << 14;
const CNT_WAS: u32 = 0xf000;
const SDR_LOAD1: u32 = 1 << 18;
const SDR_LOAD0: u32 = 1 << 19;
/// The first stage of every group, and the bit above the last.
const SDR_FIRST: u32 = 1 << 4 | 1 << 8 | CNT_WAS0 | 1 << 16 | 1 << 20;

impl Cia {
    fn new() -> Self {
        Cia {
            ta: 0xffff,
            ta_latch: 0xffff,
            tb: 0xffff,
            tb_latch: 0xffff,
            cnt_out: true,
            sdr_stages: CNT_WAS,
            ..Default::default()
        }
    }

    /// What the ports drive: outputs as written, inputs high.
    fn port_drive(&self) -> (u8, u8) {
        (self.pra | !self.ddra, self.prb | !self.ddrb)
    }

    /// A source fires: ICR bit `bit` shows from the next cycle on.
    fn fired(&mut self, bit: u8) {
        self.icr_data |= bit;
        self.icr_new |= bit;
        self.icr_ack &= !bit;
    }

    /// The ICR's part of a cycle (VICE's `cia_run_ifr_cycle`).
    fn icr_cycle(&mut self) {
        let mut st = self.icr_stages;
        if st & CLEAR0 != 0 {
            self.icr_data &= !self.icr_ack;
            if self.old {
                self.icr_data &= !0x80;
            }
            self.icr_ack = 0;
        }
        if self.icr_new & self.icr_mask != 0 {
            st |= if self.old || self.icr_read { D7_SET1 } else { D7_SET0 };
        }
        if st & D7_SET0 != 0 {
            self.icr_data |= 0x80;
        }
        self.icr_new = 0;
        self.icr_stages = (st << 1) & ICR_STAGES;
    }

    /// The serial port's part of a cycle, after the CPU's access in it.
    fn sdr_step(&mut self) {
        let st = self.sdr_stages;
        let mut feed = 0;
        if st & SDR_LOAD0 != 0 {
            match self.half_bits {
                0 => {
                    self.half_bits = 16;
                    self.shifter = (self.sdr as u16) << 1;
                }
                1 => {
                    self.shifter |= self.sdr as u16;
                    self.half_bits = 17;
                }
                _ => self.sdr_full = true,
            }
        }
        if st & CNT_TOGGLE0 != 0 {
            self.half_bits = self.half_bits.saturating_sub(1);
            if self.half_bits & 1 != 0 {
                self.cnt_out = false;
                if self.half_bits == 1 {
                    feed |= SDR_IRQ2;
                    if self.sdr_full {
                        self.shifter |= self.sdr as u16;
                        self.sdr_full = false;
                        self.half_bits = 17;
                    }
                }
            } else {
                self.shifter <<= 1;
                self.cnt_out = true;
            }
        }
        if st & SDR_IRQ0 != 0 {
            self.fired(8);
            if self.icr_mask & 8 != 0 {
                self.delay |= if self.icr_read { INT_OLD } else { self.int_first() };
            }
        }
        let mut st = ((st | feed) << 1) & !SDR_FIRST;
        if self.cnt_out {
            st |= CNT_WAS0;
        }
        self.sdr_stages = st;
        let was = st & CNT_WAS;
        self.sdr_busy = st & !CNT_WAS != 0 || (was != 0 && was != CNT_WAS);
    }

    /// CRA bit 6 changes: a byte on its way is given up, some of them with an interrupt
    /// (VICE bug 1219).
    fn sdr_turn(&mut self, out: bool) {
        let st = self.sdr_stages;
        let mut irq = (self.half_bits > 1 && self.half_bits < 15) || (self.half_bits == 15 && st & CNT_WAS2 == 0);
        if !out {
            let high = CNT_WAS1 | CNT_WAS2;
            self.sdr_finish = st & high != high
                || (self.half_bits != 2 && st & (1 | CNT_TOGGLE1) == 0 && st & CNT_TOGGLE0 != 0);
        } else if self.sdr_finish {
            irq = true;
            self.sdr_finish = false;
        }
        if irq {
            self.sdr_stages |= SDR_IRQ2;
            self.sdr_busy = true;
        }
        self.half_bits = 0;
        self.sdr_full = false;
        self.sdr_stages &= !(CNT_TOGGLES | CNT_MISSES);
        self.cnt_out = true;
    }

    /// The TOD alarm matched: ICR bit 2, and the line if enabled (as a timer underflow
    /// in the cycle that runs next).
    fn tod_alarm(&mut self) {
        self.fired(4);
        if self.icr_mask & 4 != 0 {
            self.delay |= self.int_first();
        }
    }

    /// The clock of the next mains tick if it is due in a catch-up to `to`. VICE handles a
    /// tick due in cycle k after the CPU's access in k, so one due at `to` waits (the
    /// access at `to` still sees the old time), unless it was deferred to the end of a
    /// stall: then it came before the read.
    fn tod_due(&self, to: u64) -> Option<u64> {
        let next = self.tod.next;
        (next < to || (next == to && self.tod.deferred.is_some())).then_some(next)
    }

    /// The mains tick that is due, the CIA having run the cycles before it.
    fn tod_tick(&mut self, rng: &mut ViceRand) {
        let now = self.tod.deferred.take().unwrap_or(self.tod.next);
        if self.tod.tick(now, self.cra & 0x80 != 0, rng) {
            self.tod_alarm(); // its interrupt counts from the cycle it was due
        }
    }

    /// The first stage of an interrupt on its way to the line.
    fn int_first(&self) -> u32 {
        if self.old {
            INT_OLD
        } else {
            INT0
        }
    }

    /// One cycle. Returns what happened to the interrupt line in it (`LINE_*`).
    fn cycle(&mut self) -> u8 {
        if self.sdr_busy {
            self.sdr_step();
        }
        let mut delay = self.delay;

        // timer A
        if delay & COUNT_A3 != 0 {
            self.ta = self.ta.wrapping_sub(1);
        }
        let a_out = self.ta == 0 && delay & COUNT_A2 != 0;
        if a_out {
            if (delay | self.feed) & ONESHOT_A0 != 0 {
                self.cra &= !1;
                delay &= !(COUNT_A2 | COUNT_A1 | COUNT_A0);
                self.feed &= !COUNT_A0;
            }
            // timer B counts timer A's underflows (bit 5 as well: while CNT is high, which it is)
            if self.crb & 0x41 == 0x41 {
                delay |= COUNT_B1;
            }
            delay |= LOAD_A1;
        }
        if delay & LOAD_A1 != 0 {
            self.ta = self.ta_latch;
            delay &= !COUNT_A2;
        }

        // timer B
        if delay & COUNT_B3 != 0 {
            self.tb = self.tb.wrapping_sub(1);
        }
        let b_out = self.tb == 0 && delay & COUNT_B2 != 0;
        if b_out {
            if (delay | self.feed) & ONESHOT_B0 != 0 {
                self.crb &= !1;
                delay &= !(COUNT_B2 | COUNT_B1 | COUNT_B0);
                self.feed &= !COUNT_B0;
            }
            delay |= LOAD_B1;
        }
        if delay & LOAD_B1 != 0 {
            self.tb = self.tb_latch;
            delay &= !COUNT_B2;
        }

        // timer output on PB6 and PB7: a pulse of one cycle, or a toggle
        if a_out {
            self.pb67_toggle ^= 0x40;
            if self.cra & 2 != 0 {
                if self.cra & 4 == 0 {
                    self.pb67_out |= 0x40;
                    delay |= PB6_LOW0;
                    delay &= !PB6_LOW1;
                } else {
                    self.pb67_out ^= 0x40;
                }
            }
        }
        if b_out {
            self.pb67_toggle ^= 0x80;
            if self.crb & 2 != 0 {
                if self.crb & 4 == 0 {
                    self.pb67_out |= 0x80;
                    delay |= PB7_LOW0;
                    delay &= !PB7_LOW1;
                } else {
                    self.pb67_out ^= 0x80;
                }
            }
        }
        // the end of a pulse (in toggle mode the output follows the toggle flip-flop)
        if delay & PB6_LOW1 != 0 && self.cra & 4 == 0 {
            self.pb67_out &= !0x40;
        }
        if delay & PB7_LOW1 != 0 && self.crb & 4 == 0 {
            self.pb67_out &= !0x80;
        }

        // interrupts: the ICR shows the timer's bit from the next cycle on; the line falls
        // in that cycle (6526: one later)
        if a_out {
            self.fired(1);
            if self.cra & 0x40 != 0 && (self.half_bits != 0 || self.sdr_full) {
                let close = self.sdr_stages & (CNT_TOGGLE0 | CNT_MISS0) != 0;
                self.sdr_stages |= if close { CNT_MISS1 } else { CNT_TOGGLE1 };
                self.sdr_busy = true;
            }
        }
        if b_out {
            self.fired(2);
            self.tb_lost = self.old && self.icr_read;
        }
        if (a_out && self.icr_mask & 1 != 0) || (b_out && self.icr_mask & 2 != 0) {
            // an 8521 whose ICR is read in the very cycle of the underflow pulls its line
            // a cycle later
            delay |= if self.icr_read { INT_OLD } else { self.int_first() };
        }
        self.icr_cycle();
        self.icr_read = false;
        let mut events = 0;
        if delay & ACK1 != 0 && self.ir {
            self.ir = false;
            events |= LINE_HIGH;
        }
        if delay & INT1 != 0 && !self.ir {
            self.ir = true;
            events |= LINE_LOW;
            if !self.pin_low {
                events |= LINE_EDGE;
            }
        }
        self.pin_low = self.ir;

        self.delay = ((delay << 1) & DELAY_MASK) | self.feed;
        events
    }

    /// Let up to `n` cycles pass, stopping after the first cycle in which the interrupt
    /// line changes. Returns how many cycles ran and what happened in the last (`LINE_*`).
    fn tick(&mut self, n: u64) -> (u64, u8) {
        let mut i = 0;
        while i < n {
            if self.delay == ((self.delay << 1) & DELAY_MASK) | self.feed
                && !self.sdr_busy
                && self.icr_stages == 0
                && self.icr_new == 0
            {
                // nothing is on its way: the timers just count (or stand); go on to one
                // cycle before the next underflow in one step
                let mut skip = n - i;
                if self.delay & COUNT_A3 != 0 {
                    skip = skip.min((self.ta as u64).saturating_sub(1));
                }
                if self.delay & COUNT_B3 != 0 {
                    skip = skip.min((self.tb as u64).saturating_sub(1));
                }
                if skip > 0 {
                    self.icr_read = false;
                    self.pin_low = self.ir;
                    if self.delay & COUNT_A3 != 0 {
                        self.ta -= skip as u16;
                    }
                    if self.delay & COUNT_B3 != 0 {
                        self.tb -= skip as u16;
                    }
                    i += skip;
                    continue;
                }
            }
            i += 1;
            let events = self.cycle();
            if events != 0 {
                return (i, events);
            }
        }
        (n, 0)
    }

    /// Register value without side effects; ports get the external line levels.
    fn value(&self, reg: u16, ext_a: u8, ext_b: u8) -> u8 {
        match reg & 0x0f {
            0x0 => (self.pra | !self.ddra) & ext_a,
            0x1 => {
                let mut v = (self.prb | !self.ddrb) & ext_b;
                if self.cra & 2 != 0 {
                    v = (v & !0x40) | (self.pb67_out & 0x40);
                }
                if self.crb & 2 != 0 {
                    v = (v & !0x80) | (self.pb67_out & 0x80);
                }
                v
            }
            0x2 => self.ddra,
            0x3 => self.ddrb,
            0x4 => self.ta as u8,
            0x5 => (self.ta >> 8) as u8,
            0x6 => self.tb as u8,
            0x7 => (self.tb >> 8) as u8,
            0xd => self.icr_data & if self.tb_lost { !2 } else { !0 },
            0x8..=0xb => self.tod.regs[(reg & 3) as usize], // what a peek shows: the counters
            0xc => self.sdr,
            0xe => self.cra,
            0xf => self.crb,
            _ => 0,
        }
    }

    fn read(&mut self, reg: u16, ext_a: u8, ext_b: u8) -> u8 {
        if matches!(reg & 0x0f, 0x8..=0xb) {
            return self.tod.read((reg & 3) as usize);
        }
        let mut v = self.value(reg, ext_a, ext_b);
        if reg & 0x0f == 0xd {
            // reading acknowledges, also an interrupt that is still on its way. One whose
            // line falls in this very cycle (the read has shown its bit 7) still pulls the
            // line, for one cycle: enough for an NMI
            if self.tb_lost {
                self.icr_data &= !2;
                self.tb_lost = false;
            }
            if self.old {
                // bit 7 stays a cycle longer, and comes even if the interrupt no longer does
                self.icr_data &= 0x80;
                self.icr_new = 0;
            } else {
                // everything stays for a read in the very next cycle
                if self.delay & INT0 != 0 && self.icr_data & 0x1f != 0 {
                    self.icr_data |= 0x80;
                    v = self.icr_data;
                }
                self.icr_ack |= self.icr_data;
                self.icr_stages &= !D7_SET0;
            }
            self.icr_stages |= CLEAR1 | READ0;
            self.ir = false;
            self.icr_read = true;
            self.delay &= !(INT_OLD | INT0);
            if self.delay & INT1 != 0 {
                self.delay |= ACK0;
            }
        }
        v
    }

    fn write(&mut self, reg: u16, v: u8) {
        match reg & 0x0f {
            0x0 => self.pra = v,
            0x1 => self.prb = v,
            0x2 => self.ddra = v,
            0x3 => self.ddrb = v,
            0x8..=0xb => {
                if self.tod.write((reg & 3) as usize, v, self.crb) {
                    self.tod_alarm();
                }
            }
            0xc => {
                if self.cra & 0x40 != 0 {
                    self.sdr_stages |= SDR_LOAD1;
                    self.sdr_busy = true;
                }
                self.sdr = v;
            }
            0x4 => {
                self.ta_latch = (self.ta_latch & 0xff00) | v as u16;
                if self.delay & LOAD_A2 != 0 {
                    self.ta = (self.ta & 0xff00) | v as u16; // the timer is just being loaded
                }
            }
            0x5 => {
                self.ta_latch = (self.ta_latch & 0x00ff) | (v as u16) << 8;
                if self.delay & LOAD_A2 != 0 {
                    self.ta = (self.ta & 0x00ff) | (v as u16) << 8;
                }
                if self.cra & 1 == 0 {
                    self.delay |= LOAD_A0; // a stopped timer takes the latch
                }
            }
            0x6 => {
                self.tb_latch = (self.tb_latch & 0xff00) | v as u16;
                if self.delay & LOAD_B2 != 0 {
                    self.tb = (self.tb & 0xff00) | v as u16;
                }
            }
            0x7 => {
                self.tb_latch = (self.tb_latch & 0x00ff) | (v as u16) << 8;
                if self.delay & LOAD_B2 != 0 {
                    self.tb = (self.tb & 0x00ff) | (v as u16) << 8;
                }
                if self.crb & 1 == 0 {
                    self.delay |= LOAD_B0;
                }
            }
            0xd => {
                if v & 0x80 != 0 {
                    self.icr_mask |= v & 0x1f;
                } else {
                    self.icr_mask &= !(v & 0x1f);
                }
                if self.icr_data & self.icr_mask != 0 {
                    // enabling a source that has already fired
                    if !self.ir && (self.old || self.icr_stages & READ1 == 0) {
                        self.delay |= self.int_first();
                        self.icr_stages |= if self.old { D7_SET1 } else { D7_SET0 };
                    }
                } else if self.old && self.icr_stages & CLEAR_1 != 0 {
                    self.delay &= !INT0;
                    self.icr_stages &= !D7_SET0;
                }
            }
            0xe => {
                if (v ^ self.cra) & 0x40 != 0 {
                    self.sdr_turn(v & 0x40 != 0);
                }
                if v & 1 != 0 {
                    self.delay |= COUNT_A1 | COUNT_A0;
                    self.feed |= COUNT_A0;
                    if self.cra & 1 == 0 {
                        self.pb67_toggle |= 0x40; // the toggle starts high
                    }
                } else {
                    self.delay &= !(COUNT_A1 | COUNT_A0);
                    self.feed &= !COUNT_A0;
                }
                if v & 2 != 0 {
                    if v & 4 == 0 {
                        if self.delay & PB6_LOW1 == 0 {
                            self.pb67_out &= !0x40;
                        } else {
                            self.pb67_out |= 0x40;
                        }
                    } else {
                        self.pb67_out = (self.pb67_out & !0x40) | (self.pb67_toggle & 0x40);
                    }
                }
                if v & 8 != 0 {
                    self.feed |= ONESHOT_A0;
                } else {
                    self.feed &= !ONESHOT_A0;
                }
                if v & 0x10 != 0 {
                    self.delay |= LOAD_A0;
                }
                if v & 0x20 != 0 {
                    // counts CNT edges: there are none
                    self.delay &= !(COUNT_A1 | COUNT_A0);
                    self.feed &= !COUNT_A0;
                }
                self.cra = v & !0x10;
            }
            0xf => {
                if v & 1 != 0 {
                    self.delay |= COUNT_B1 | COUNT_B0;
                    self.feed |= COUNT_B0;
                    if self.crb & 1 == 0 {
                        self.pb67_toggle |= 0x80;
                    }
                } else {
                    self.delay &= !(COUNT_B1 | COUNT_B0);
                    self.feed &= !COUNT_B0;
                }
                if v & 2 != 0 {
                    if v & 4 == 0 {
                        if self.delay & PB7_LOW1 == 0 {
                            self.pb67_out &= !0x80;
                        } else {
                            self.pb67_out |= 0x80;
                        }
                    } else {
                        self.pb67_out = (self.pb67_out & !0x80) | (self.pb67_toggle & 0x80);
                    }
                }
                if v & 8 != 0 {
                    self.feed |= ONESHOT_B0;
                } else {
                    self.feed &= !ONESHOT_B0;
                }
                if v & 0x10 != 0 {
                    self.delay |= LOAD_B0;
                }
                if v & 0x60 != 0 {
                    // counts CNT edges (none) or timer A's underflows (`cycle`)
                    self.delay &= !(COUNT_B1 | COUNT_B0);
                    self.feed &= !COUNT_B0;
                }
                self.crb = v & !0x10;
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- the bus

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Ram,
    Basic,
    Kernal,
    Char,
    Io,
    /// The expansion port's business: `C64Bus::cart_read`.
    Cart,
}

crate::state::walk_enum!(Page { Ram, Basic, Kernal, Char, Io, Cart });

/// The VIC's per-line state (counters, flip-flops, sprite DMA) and the recorded lines of
/// the frame being drawn and of the last complete one.
#[derive(Clone)]
struct VicLines {
    cur: Vec<LineRec>,
    last: Vec<LineRec>,
    /// The line being recorded (`crate::vicdraw`).
    rec: LineRec,
    /// The line cycle of the next thing `line_events` has to do on this line.
    event_at: u64,
    /// The row counter reset and the character fetches of this badline are still to come.
    matrix_due: bool,
    /// A write to $D011 at this line cycle has just made the line a badline
    /// (`late_badline`), and the index in the matrix buffer its first character goes to.
    late: Option<(u64, usize)>,
    /// How many of the line's first fetched characters are read before the VIC has the bus
    /// (a badline that began in mid-line), and the colour they get.
    matrix_open: usize,
    bus_colour: u8,
    vcbase: u16,
    vc: u16,
    rc: u8,
    display: bool,
    badline: bool,
    /// The border flip-flops as the line started.
    border: Border,
    /// The g-accesses made on this line so far, the cycle of the next one (`u64::MAX` when
    /// all 40 are made), and how many were made in display state (VICE's `vmli`).
    gcol: usize,
    g_due: u64,
    vmli: usize,
    /// The sprite fetches decided in cycle 55: sprite n's pointer and data are read in
    /// line cycles 57 + 2n and 58 + 2n (NTSC: one later) from `s_line` (the clock of that
    /// line's start) on, sprites 3-7 early in the next line; `s_done` of them are made, from data counters
    /// `s_mc` of the sprites in `s_dma`.
    s_line: u64,
    s_done: usize,
    s_mc: [u8; 8],
    s_dma: u8,
    /// Sprite 0 got its DMA at the second check (cycle 56 on the chip): BA has been low
    /// for only three cycles at its first data byte, which is then the bus's ($FF, or what
    /// the CPU wrote to a VIC register in that cycle: VICE's `prefetch_cycles`).
    s_late0: bool,
    /// What the CPU's accesses to the VIC's registers put on its bus in the 16 cycles of these
    /// fetches (VICE's `last_bus_phi2`), $FF where there was none.
    s_bus: [u8; 16],
    /// The clock of the next fetch of either kind: `vic_catch_up` is due.
    due: u64,
    /// $D011 before its last write, and the clock of that write: the g-accesses see the
    /// video mode one cycle late.
    d011_old: u8,
    d011_at: u64,
    /// The matrix buffer, filled by the c-accesses of a badline.
    codes: [u8; 40],
    colors: [u8; 40],
    dma: u8,
    disp: u8,
    /// Y expansion flip-flops.
    ff: u8,
    mcbase: [u8; 8],
    next_on: u8,
    next: [[u8; 3]; 8],
    /// Bit c: the VIC holds BA low in cycle c of this line (a badline's c-accesses, sprite
    /// data fetches), so the CPU stops at its next read.
    ba: Ba,
    /// The sprite part of the next line's `ba` (sprites 3-7 are fetched at its start).
    ba_next: u64,
    /// This line's cycle 58 (`C64Bus::cycle58`) is done.
    c58_done: bool,
    /// This line's display check (`C64Bus::display_check`) is done.
    disp_done: bool,
    /// The cycle of this line's next sprite check: the chip checks in cycles 55 and 56
    /// (`Video::sprite_check` and the one after), then none until the next line.
    spr_check: u64,
}

crate::state::walk_fields!(VicLines {
    cur, last, rec, event_at, matrix_due, late, matrix_open, bus_colour, vcbase, vc, rc, display, badline,
    border, gcol, g_due, vmli, s_line, s_done, s_mc, s_dma, s_late0, s_bus, due, d011_old, d011_at, codes, colors,
    dma, disp, ff, mcbase, next_on, next, ba, ba_next, c58_done, disp_done, spr_check,
});

impl VicLines {
    fn new(video: Video) -> Self {
        VicLines {
            cur: vec![EMPTY_LINE; video.lines_per_frame() as usize],
            last: vec![EMPTY_LINE; video.lines_per_frame() as usize],
            rec: EMPTY_LINE,
            event_at: u64::MAX,
            matrix_due: false,
            late: None,
            matrix_open: 0,
            bus_colour: 0,
            vcbase: 0,
            vc: 0,
            rc: 0,
            display: false,
            badline: false,
            border: Border::CLOSED,
            gcol: 0,
            g_due: u64::MAX,
            vmli: 0,
            s_line: 0,
            s_done: 8,
            s_mc: [0; 8],
            s_dma: 0,
            s_late0: false,
            s_bus: [0xff; 16],
            due: u64::MAX,
            d011_old: 0,
            d011_at: u64::MAX,
            codes: [0; 40],
            colors: [0; 40],
            dma: 0,
            disp: 0,
            ba: 0,
            ba_next: 0,
            spr_check: video.sprite_check(),
            c58_done: false,
            disp_done: false,
            ff: 0xff,
            mcbase: [0; 8],
            next_on: 0,
            next: [[0; 3]; 8],
        }
    }
}

/// The cycle (counted from 0) of a line's first g-access: the chip's cycle 16.
const GFX_CYCLE: u64 = 15;
/// The cycle (counted from 0) of a badline's first character fetch: the chip's cycle 15.
/// One cycle earlier the row counter is reset.
const MATRIX_CYCLE: u64 = 14;
/// The CPU's reset sequence: the first opcode is fetched this many cycles after power-on
/// (as in VICE, whose clock and raster both start at 0).
const RESET_CYCLES: u64 = 6;
/// The cycle (counted from 0) of the chip's cycle 58: the row counter.
const C58_CYCLE: u64 = 57;

/// A bit per cycle of a line.
type Ba = u128;

const fn cycles(first: u64, last: u64) -> Ba {
    ((1 << (last + 1)) - 1) & !((1 << first) - 1)
}
/// BA is low from three cycles before a badline's 40 character fetches to their end:
/// the chip's cycles 12-54.
const BADLINE_BA: Ba = cycles(11, 53);
/// Per `Video` and sprite: the cycles BA is low for its fetch, in the line of the sprite
/// check and in the line after it (PAL: the chip's cycles 55-59 for sprite 0, two later for
/// each next one).
static SPRITE_BA: [[(Ba, u64); 8]; 3] = [sprite_ba(Video::Pal), sprite_ba(Video::OldNtsc), sprite_ba(Video::Ntsc)];

const fn sprite_ba(v: Video) -> [(Ba, u64); 8] {
    let len = v.cycles_per_line();
    let mut t = [(0, 0); 8];
    let mut n = 0;
    while n < 8 {
        let from = v.sprite_check() + 2 * n as u64;
        let low = cycles(from, from + 4);
        t[n] = (low & ((1 << len) - 1), (low >> len) as u64);
        n += 1;
    }
    t
}

/// Input pull-ups of the 6510 port: bits 0-2 (LORAM/HIRAM/CHAREN) and 4 (cassette sense).
const PORT_PULLUPS: u8 = 0x17;
/// Port bits that float when they are inputs: 3 (cassette write), 6 and 7 (not connected).
const PORT_FLOATING: u8 = 0xc8;

/// A view of memory for [`C64Bus::peek_bank`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bank {
    /// As the CPU sees it now ($01 decides).
    Cpu,
    /// The 64 KB of RAM.
    Ram,
    /// The I/O chips at $D000-$DFFF, RAM elsewhere.
    Io,
}

/// One write of the CPU to a logged address ([`C64::log_writes`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Write {
    /// Cycles since power-on, the frame since power-on, the raster line and the cycle in it
    /// (from 0) of the write itself (in py65 mode: of its instruction's start).
    pub clock: u64,
    pub frame: u64,
    pub line: u16,
    pub cycle: u8,
    /// The instruction that wrote; for what an interrupt pushes on the stack, the
    /// instruction it came before.
    pub pc: u16,
    pub addr: u16,
    /// What was there: the RAM's byte (also under ROM), or a chip's register as last
    /// written ($D019, $D01A and the CIAs as a read shows them). For $00/$01 the register.
    pub old: u8,
    /// The byte the CPU wrote.
    pub new: u8,
    /// It went to a chip ($D000-$DFFF with the I/O banked in), or to the port at $00/$01;
    /// false: to RAM.
    pub io: bool,
    /// A transfer of the RAM expansion wrote it, no instruction; `pc` is the instruction
    /// it held up.
    pub dma: bool,
    /// With `dma`: a script or another [`poke`](C64Bus::poke) started it, not the program.
    pub poked: bool,
    /// False: it never got there. A cartridge or memory expansion took it for its own
    /// memory, or a transfer began before it.
    pub stored: bool,
}

#[derive(Clone)]
struct WriteLog {
    /// A bit per address.
    on: [u64; 1024],
    pc: u16,
    /// The opcode that ran last, and the last read of a chip: address and value.
    op: u8,
    chip: Option<(u16, u8)>,
    /// The transfer under way: `Write::poked`.
    poked: bool,
    writes: Vec<Write>,
    /// If set: the writes that no instruction made (`poke`, typed keys), whatever is logged.
    outside: Option<Vec<Write>>,
}

/// What the VIC fetched (`Fetch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fetched {
    /// The code and colour of a character, into the matrix buffer's place `j`; `open`:
    /// nothing was fetched (a badline begun in mid-line).
    Matrix { j: u8, color: u8, open: bool },
    /// The 8 pixels of a column.
    Graphic { col: u8, idle: bool },
    /// Sprite `n`'s pointer, and byte `i` of its data; `bus`: not from memory.
    Pointer { n: u8 },
    Sprite { n: u8, i: u8, bus: bool },
    /// Sprite `n`'s Y matched: it begins to be fetched.
    Begins { n: u8 },
}

/// One fetch of the VIC. A write is seen by it if its clock is lower.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fetch {
    pub clock: u64,
    pub what: Fetched,
    /// The address in RAM; for the character ROM the VIC's ($1000-$1FFF, $9000-$9FFF).
    pub addr: u16,
    pub place: FetchedFrom,
    pub value: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FetchedFrom {
    Ram,
    CharRom,
    Cart,
}

/// Where the CPU's access to an address goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Space {
    /// $00, $01.
    Port,
    Ram,
    Rom,
    Io,
    Cart,
}

/// One pixel of the picture `C64Bus::draw` would draw now.
#[derive(Clone, Copy)]
pub(crate) struct Pixel {
    /// Its raster line, and the clock at which that line began.
    pub line: u16,
    pub start: u64,
    pub color: u8,
    pub seen: crate::vicdraw::Seen,
}

/// An input script's waits for reads of the CPU, one after the other (two can come within one
/// instruction): each for the `left`th of `addr`, before which `actions` are carried out.
#[derive(Clone)]
pub(crate) struct ReadWait {
    pub open: std::collections::VecDeque<(u16, u64, Vec<crate::input::Action>)>,
    /// The frame and clock those over happened at, until the script has taken note.
    pub done: std::collections::VecDeque<(u64, u64)>,
}

/// `C64Bus::dma`: a RAM expansion's transfer begins with the CPU's next read; it waits for a
/// write to $FF00; that write has begun it.
const DMA_NOW: u8 = 1;
const DMA_AT_FF00: u8 = 2;
const DMA_BY_FF00: u8 = 4;
/// With DMA_NOW: a `poke` started it, not the CPU.
const DMA_BY_POKE: u8 = 8;

/// Everything except the CPU.
#[derive(Clone)]
pub struct C64Bus {
    pub ram: Box<[u8; 0x10000]>,
    pub color: Box<[u8; 0x400]>,
    roms: Roms,
    map: [Page; 16],
    port_ddr: u8,
    port: u8,
    /// The last level each port line was driven to as an output.
    port_kept: u8,
    /// Bits 6 and 7 as floating inputs: the charge each holds and the clock after which
    /// it has leaked away (VICE's `data_set_bit6/7`, `data_set_clk_bit6/7`).
    port_charge: [(u8, u64); 2],
    /// VICE's shared random numbers (`crate::vicerand`), seeded as `x64sc -seed`.
    rng: ViceRand,
    cia1: Cia,
    cia2: Cia,
    pub vic: [u8; 0x40],
    raster_cmp: u16,
    /// The raster compare matched in the last cycle compared (VICE's
    /// `raster_irq_triggered`): an interrupt needs a cycle without a match first.
    raster_match: bool,
    /// When the compare next has to be made (a compare write: the cycle after it; line 0:
    /// its second cycle, when the counter turns from 311 to 0), or MAX.
    raster_due: u64,
    /// The light pen: its line (PB4 of CIA 1) is low; it has latched in this frame; the
    /// latched position ($D013, $D014).
    pen_low: bool,
    pen_done: bool,
    pen: (u8, u8),
    /// PAL or NTSC, and whether the VIC is one of the older chips (6569, 6567).
    video: Video,
    old_vic: bool,
    /// A RAM expansion at $DF00 (`set_reu`), and what it is about to do (`DMA_*`).
    reu: Option<Box<Reu>>,
    /// A cartridge or another memory expansion.
    cart: Option<Box<Cart>>,
    dma: u8,
    vic_latch: u8,
    vic_enable: u8,
    den_latch: bool,
    coll_ss: u8,
    coll_sb: u8,
    /// The draws of this line's cycles before `coll_done` are in `coll_ss`/`coll_sb` already
    /// (a read in the middle of the line counted them); those before `ss_skip`/`sb_skip` were
    /// cleared by a read of $D01E/$D01F (from the next line on, a line's cycles less).
    coll_done: usize,
    ss_skip: usize,
    sb_skip: usize,
    /// When $D019 last acknowledged the sprite-sprite and sprite-background interrupt
    /// (0 = never): the collisions found when detection starts late latch only after it.
    coll_ack_at: [u64; 2],
    /// The SID: registers and envelopes (`crate::sid`).
    pub sid: Sid,
    /// When set, every SID write is appended (`c64run --sid-log`).
    pub sid_log: Option<Vec<SidWrite>>,
    /// Keyboard matrix: bit cleared = key down; index = column (PA bit), bit = row (PB bit).
    pub keys: [u8; 8],
    /// Joystick port 2 / 1, active low (bit 0 up, 1 down, 2 left, 3 right, 4 fire).
    pub joy2: u8,
    pub joy1: u8,
    /// Keys waiting for the KERNAL's keyboard buffer ($0277, count in $C6), as VICE's
    /// `kbdbuf` queue: at the start of each frame (VICE's vsync), when the buffer is empty,
    /// up to 10 of them go in.
    pub key_queue: std::collections::VecDeque<u8>,
    /// Let the VIC stop the CPU (BA) for a badline's character fetches and for sprite fetches.
    pub badlines: bool,
    /// Find sprite collisions line by line, as the VIC does: needed only for the
    /// registers $D01E/$D01F and their interrupts (about 3.5 times slower). Off at the
    /// start; switched on by the program's first read of $D01E/$D01F or when it enables a
    /// collision interrupt (`collisions_on`).
    pub collisions: bool,
    vl: VicLines,
    /// The draw pipeline that finds collisions line by line (with `collisions`).
    coll: Option<Box<Draw>>,
    pub line: u16,
    line_cycle: u64,
    pub frame: u64,
    /// All cycles including stolen ones. A u64 of C64 cycles takes 590,000 years to run
    /// out; setting it near `u64::MAX` by hand is not supported (`u64::MAX` marks "never"
    /// in the interrupt bookkeeping).
    pub clock: u64,
    pub stolen: u64,
    pub sid_writes: u64,
    /// The first value written to $D7FF: VICE's "debug cartridge", through which test
    /// programs report their result (0 = passed). VICE ends at that write; later ones (the
    /// second write of an `INC $D7FF`) are ignored until this is set to None again.
    pub debug_exit: Option<u8>,
    /// The clock of that write.
    pub debug_exit_at: u64,
    picture: Vec<u8>,
    /// The cycle in which the NMI line fell (an edge the CPU has not taken yet), or MAX.
    nmi_at: u64,
    /// Each CPU access is one cycle (the real-chip core puts every cycle on the bus): a
    /// read waits while BA is low, then the access happens and one cycle passes. Without
    /// it (py65 mode) an instruction's time passes after it (`tick`).
    exact: bool,
    /// The CIAs have run up to this clock; they catch up when something looks at them
    /// (`sync_cias`).
    cia_clock: u64,
    /// The first cycle in which the IRQ line (VIC and CIA 1) is low; `u64::MAX` while high.
    irq_at: u64,
    /// The line's last low stretch that is over: first low cycle, first high cycle. The
    /// CPU can have seen the line low in the cycle before an acknowledge.
    irq_was: (u64, u64),
    /// While the CPU waits for BA: when the wait began, until the VIC pulls the IRQ line in
    /// it; `u64::MAX` otherwise (`irq_changed`).
    stall_from: u64,
    /// When the CPU's last three cycles ran (the last one last), for the interrupt
    /// decision in `C64::step`: a stall can lie between two cycles of an instruction.
    cpu_cycles: [u64; 3],
    /// A 1541 on the serial bus as unit 8 (`crate::drive1541`); `None` = no drive, the bus
    /// lines read high.
    pub drive: Option<Box<Drive1541>>,
    /// The bank the VIC sees for one cycle while the glue chip switches (`bank_switched`).
    bank_glitch: Option<u16>,
    /// CIA2's port A as the bus last saw it (PRA | !DDRA): VICE tells the bus only changes.
    iec_pa: u8,
    /// Without a drive, the bus's copy of that port, inverted (VICE's `iec_fast_1541`):
    /// all ones until the port first changes.
    iec_fast: u8,
    /// Set by `C64::log_writes`.
    write_log: Option<Box<WriteLog>>,
    /// Set by `log_fetches`.
    fetch_log: Option<Box<Vec<Fetch>>>,
    /// An input script waits for a read (`crate::input`).
    pub(crate) read_wait: Option<Box<ReadWait>>,
    /// If set, collects the input actions carried out (c64run --input-log).
    pub input_log: Option<Vec<crate::input::Action>>,
}

crate::state::walk_fields!(C64Bus {
    ram, color, map, port_ddr, port, port_kept, port_charge, rng, cia1, cia2, vic, raster_cmp, raster_match,
    raster_due, pen_low, pen_done, pen, video, old_vic, reu, dma, cart, vic_latch, vic_enable, den_latch, coll_ss, coll_sb, coll_done, ss_skip, sb_skip, coll_ack_at,
    sid, keys, joy2, joy1, key_queue, badlines, collisions, vl, coll, line, line_cycle, frame, clock,
    debug_exit, debug_exit_at, nmi_at, exact, cia_clock, irq_at, irq_was, stall_from, cpu_cycles, bank_glitch,
    iec_pa, iec_fast,
} skip {
    roms, picture, sid_log, drive, write_log, fetch_log, read_wait, input_log,
} tools {
    stolen, sid_writes,
});

impl C64Bus {
    /// Power on as `x64sc -seed 1` does (`with_seed`).
    pub fn new(roms: Roms) -> Self {
        Self::with_seed(roms, 1)
    }

    /// Power on with VICE's random numbers seeded as `x64sc -seed SEED` seeds them: the
    /// RAM pattern's flipped bits, the TOD jitter and the port bits' leak times are then
    /// the same as in that VICE run.
    pub fn with_seed(roms: Roms, seed: u64) -> Self {
        let mut rng = ViceRand::new(seed);
        rng.next_u32(); // the VIC's VSP-bug channels (vicii-cycle.c), drawn before the RAM
        rng.next_u32();
        let ram = crate::vicerand::power_on_ram(&mut rng);
        let mut b = C64Bus {
            ram,
            color: Box::new(crate::colorram::POWER_ON), // VICE's power-on pattern
            roms,
            map: [Page::Ram; 16],
            port_ddr: 0, // reset: all inputs, banking from the pull-ups (the KERNAL sets $2F/$37)
            port: 0,
            port_kept: 0,
            port_charge: [(0, u64::MAX); 2],
            rng,
            cia1: Cia::new(),
            cia2: Cia::new(),
            vic: [0; 0x40],
            raster_cmp: 0,
            // VICE's reset: line 0, compare 0, not yet triggered, so its first cycle
            // matches and latches the raster interrupt
            raster_match: true,
            raster_due: u64::MAX,
            pen_low: false,
            pen_done: false,
            pen: (0, 0),
            video: Video::Pal,
            old_vic: false,
            reu: None,
            cart: None,
            dma: 0,
            vic_latch: 1,
            vic_enable: 0,
            den_latch: false,
            coll_ss: 0,
            coll_sb: 0,
            coll_done: 0,
            ss_skip: 0,
            sb_skip: 0,
            coll_ack_at: [0; 2],
            sid: Sid::new(0),
            sid_log: None,
            keys: [0xff; 8],
            joy2: 0xff,
            joy1: 0xff,
            key_queue: std::collections::VecDeque::new(),
            badlines: true,
            collisions: false,
            vl: VicLines::new(Video::Pal),
            coll: None,
            line: 0,
            line_cycle: 0,
            frame: 0,
            clock: 0,
            stolen: 0,
            sid_writes: 0,
            debug_exit: None,
            debug_exit_at: 0,
            picture: vec![0; PIC_W * PIC_H],
            nmi_at: u64::MAX,
            exact: false,
            cia_clock: 0,
            irq_at: u64::MAX,
            irq_was: (u64::MAX, 0),
            stall_from: u64::MAX,
            cpu_cycles: [0; 3],
            drive: None,
            iec_pa: 0xff,
            iec_fast: 0xff,
            write_log: None,
            fetch_log: None,
            read_wait: None,
            input_log: None,
            bank_glitch: None,
        };
        b.sid.noise_seed = seed;
        b.remap();
        b
    }

    /// The level on the 6510 port lines: outputs as written, inputs pulled up. Bits 3, 6
    /// and 7 have nothing to pull them: as inputs they keep the level they last had as
    /// outputs. Bit 3 keeps it for good (as in VICE); bits 6 and 7 hold a charge that leaks
    /// away after 350,000 to 420,000 cycles (`charge_port`).
    fn port_level(&self) -> u8 {
        let mut floating = self.port_kept & PORT_FLOATING & 0x08;
        for (k, bit) in [(0, 0x40), (1, 0x80)] {
            let (level, until) = self.port_charge[k];
            if until >= self.clock {
                floating |= level & bit;
            }
        }
        (self.port & self.port_ddr) | (!self.port_ddr & (PORT_PULLUPS | floating))
    }

    /// Bit 6 (`k` 0) or 7 (`k` 1) gets a fresh charge: `level` until the leak time, which
    /// VICE draws at random (`C64_CPU6510_DATA_PORT_FALL_OFF_CYCLES` + up to a fifth more).
    fn charge_port(&mut self, k: usize, level: u8) {
        const FALL_OFF: u32 = 350_000;
        let until = self.clock + (FALL_OFF + self.rng.unsigned(0, FALL_OFF / 5)) as u64;
        self.port_charge[k] = (level, until);
    }

    /// After a write to $00 or $01.
    fn port_written(&mut self) {
        self.port_kept = (self.port_kept & !self.port_ddr) | (self.port & self.port_ddr);
        self.remap();
    }

    fn remap(&mut self) {
        let bits = self.port_level() & 7;
        let (loram, hiram, charen) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        let (game, exrom) = self.cart.as_ref().map_or((false, false), |c| c.lines());
        let takes_ram = self.cart.as_ref().is_some_and(|c| c.takes_ram());
        for (i, page) in self.map.iter_mut().enumerate() {
            *page = match i {
                0 => Page::Ram,
                0xd if game && !exrom => Page::Io,
                _ if game && !exrom => Page::Cart, // ultimax: no RAM above $1000, no ROM of the C64's
                8 | 9 if exrom && loram && hiram => Page::Cart,
                0xa | 0xb if game && hiram => Page::Cart,
                0xa | 0xb if loram && hiram => Page::Basic,
                0xd if bits & 3 != 0 && !(game && bits == 1) => {
                    if charen {
                        Page::Io
                    } else {
                        Page::Char
                    }
                }
                0xe | 0xf if hiram => Page::Kernal,
                _ if takes_ram => Page::Cart,
                _ => Page::Ram,
            };
        }
    }

    /// Whether the CPU reads ROM (BASIC or KERNAL) at `addr` as banked now.
    pub fn in_rom(&self, addr: u16) -> bool {
        matches!(self.map[(addr >> 12) as usize], Page::Basic | Page::Kernal)
    }

    /// What the CPU would read, without side effects and without running anything (for
    /// tools). For the I/O chips it is their registers as they stand: $D01E/$D01F hold the
    /// collisions drawn so far (a read draws up to its cycle first), colour RAM its low
    /// nibble only (a read has the VIC's byte in the upper four bits), $DE00-$DFFF 0 (a
    /// read has the VIC's byte), $DD00 the serial lines as the drive last left them.
    /// [`read_copy`](Self::read_copy) gives what a read returns.
    pub fn peek(&self, addr: u16) -> u8 {
        match addr {
            0 => return self.port_ddr,
            1 => return self.port_level(),
            _ => {}
        }
        match self.map[(addr >> 12) as usize] {
            Page::Ram => self.ram[addr as usize],
            Page::Basic => self.roms.basic[(addr - 0xa000) as usize],
            Page::Kernal => self.roms.kernal[(addr - 0xe000) as usize],
            Page::Char => self.roms.chargen[(addr & 0x0fff) as usize],
            Page::Io if (0xd400..0xd800).contains(&addr) => self.sid.peek(self.clock, addr as u8),
            Page::Io => self.io_value(addr),
            Page::Cart => self.cart.as_ref().and_then(|c| c.peek(addr, self.ram[addr as usize])).unwrap_or(0),
        }
    }

    /// The cycle in the raster line (0-62), as VICE's monitor counts it.
    pub fn cycle(&self) -> u8 {
        self.line_cycle as u8
    }

    /// Write `v` to `addr` as the CPU would (RAM under a ROM, a chip's register where the
    /// I/O is), but in no time: between two instructions, the clock stands still.
    pub fn poke(&mut self, addr: u16, v: u8) {
        self.log_outside(addr, v);
        let now = self.dma & (DMA_NOW | DMA_BY_POKE);
        self.dma &= !now;
        self.store(addr, v);
        self.dma |= if self.dma & DMA_NOW != 0 { DMA_BY_POKE } else { now };
    }

    /// Note a write that no instruction makes.
    fn log_outside(&mut self, addr: u16, new: u8) {
        if self.write_log.as_ref().is_none_or(|l| l.outside.is_none()) {
            return;
        }
        let io = matches!(self.space(addr), Space::Io | Space::Port);
        let old = if io { self.peek(addr) } else { self.ram[addr as usize] };
        let (clock, frame, line, cycle) = (self.clock, self.frame, self.line, self.line_cycle as u8);
        if let Some(o) = self.write_log.as_mut().and_then(|l| l.outside.as_mut()) {
            o.push(Write { clock, frame, line, cycle, pc: 0, addr, old, new, io, dma: false, poked: false, stored: true });
        }
    }

    /// Where the CPU's reads of `addr` go now.
    pub(crate) fn space(&self, addr: u16) -> Space {
        match self.map[(addr >> 12) as usize] {
            _ if addr < 2 => Space::Port,
            Page::Ram => Space::Ram,
            Page::Io => Space::Io,
            Page::Cart => Space::Cart,
            _ => Space::Rom,
        }
    }

    /// Log every fetch of the VIC from now on (`take_fetches`).
    pub(crate) fn log_fetches(&mut self) {
        self.fetch_log = Some(Box::default());
    }

    pub(crate) fn take_fetches(&mut self) -> Vec<Fetch> {
        self.fetch_log.take().map(|l| *l).unwrap_or_default()
    }

    /// Note the fetch of `value` at the VIC's address `a`.
    #[cold]
    #[inline(never)]
    fn log_fetch(&mut self, clock: u64, what: Fetched, half: usize, a: u16, value: u8) {
        let bank = self.vic_bank();
        let place = if self.cart.as_ref().is_some_and(|c| c.ultimax(half)) && a & 0x3000 == 0x3000 {
            FetchedFrom::Cart
        } else if self.cart.as_ref().is_none_or(|c| !c.ultimax(half)) && bank & 0x4000 == 0 && a & 0x3000 == 0x1000 {
            FetchedFrom::CharRom
        } else {
            FetchedFrom::Ram
        };
        if let Some(l) = &mut self.fetch_log {
            l.push(Fetch { clock, what, addr: bank + (a & 0x3fff), place, value });
        }
    }

    /// What a CPU read of `addr` returns now, without its side effects on this machine:
    /// for I/O the read runs on a copy (all but the sound renderer and the SID log), so it
    /// has what only a read works out: the serial lines at $DD00 (the drive caught up on
    /// the copy), the VIC's byte in colour RAM's upper bits and at $DE00-$DFFF. Elsewhere
    /// `peek`. c64run's --peek and --expect read this way.
    pub fn read_copy(&mut self, addr: u16) -> u8 {
        if addr < 2 || !matches!(self.map[(addr >> 12) as usize], Page::Io) {
            return self.peek(addr);
        }
        self.io_read_on_copy(addr)
    }

    /// `read_copy` in the given bank: `Bank::Io` reads the chips at $D000-$DFFF on a copy
    /// whatever $01 says (the SID's registers as last written, as `peek_bank`), the
    /// other banks are `read_copy` and `peek_bank`.
    pub fn read_copy_bank(&mut self, bank: Bank, addr: u16) -> u8 {
        match bank {
            Bank::Cpu => self.read_copy(addr),
            Bank::Io if (0xd000..0xe000).contains(&addr) && !(0xd400..0xd800).contains(&addr) => {
                self.io_read_on_copy(addr)
            }
            _ => self.peek_bank(bank, addr),
        }
    }

    fn io_read_on_copy(&mut self, addr: u16) -> u8 {
        let kept = (self.sid.audio.take(), self.sid_log.take(), self.write_log.take(), self.read_wait.take());
        let fetches = self.fetch_log.take();
        let mut copy = self.clone();
        (self.sid.audio, self.sid_log, self.write_log, self.read_wait) = kept;
        self.fetch_log = fetches;
        copy.io_read(addr)
    }

    /// What a tool reads at `addr` in the given bank, without side effects: `Bank::Cpu` is
    /// [`peek`](Self::peek); `Bank::Ram` is the RAM, under the ROMs and the I/O too;
    /// `Bank::Io` is the chips at $D000-$DFFF (colour RAM included) whatever $01 says, and
    /// RAM elsewhere. Like the `bank` command of VICE's monitor, whose SID shows the values
    /// last written ($D400-$D418; the read-only $D419-$D41C as a read sees them). The other
    /// chips as [`peek`](Self::peek) has them (registers as they stand).
    pub fn peek_bank(&self, bank: Bank, addr: u16) -> u8 {
        match bank {
            Bank::Cpu => self.peek(addr),
            Bank::Io if (0xd000..0xe000).contains(&addr) => self.io_value(addr),
            Bank::Ram | Bank::Io => self.ram[addr as usize],
        }
    }

    /// A byte of the character ROM (0-$FFF).
    pub(crate) fn rom_glyph(&self, a: u16) -> u8 {
        self.roms.chargen[a as usize]
    }

    /// A VIC register as last written.
    pub(crate) fn vic_register(&self, r: usize) -> u8 {
        self.vic[r]
    }

    /// The record of a raster line as it was drawn last: in this frame, if the beam has
    /// passed it, else in the one before.
    pub(crate) fn drawn_line(&self, line: u16) -> &crate::vicdraw::LineRec {
        let l = line as usize;
        if line < self.line { &self.vl.cur[l] } else { &self.vl.last[l] }
    }

    /// The ROMs, for the check that a saved state meets the ones it ran with.
    pub(crate) fn rom_bytes(&self) -> [&[u8]; 3] {
        [&self.roms.kernal[..], &self.roms.basic[..], &self.roms.chargen[..]]
    }

    /// Which CIA chips the machine has: the 6526 of the older boards (true) or the 8521
    /// of the C64C (false, the default, as in VICE's default machine).
    pub fn set_old_cias(&mut self, old: bool) {
        self.cia1.old = old;
        self.cia2.old = old;
    }

    /// Are $DF20-$DFFF the RAM expansion's registers again? Not where a cartridge can answer
    /// there itself.
    pub(crate) fn reu_mirrors(&self) -> bool {
        self.reu.is_some() && self.cart.as_ref().is_none_or(|c| !c.answers_df00())
    }

    pub(crate) fn has_old_vic(&self) -> bool {
        self.old_vic
    }

    /// Which VIC the machine has: that of the older boards (true: 6569, NTSC 6567) or the
    /// C64C's (false, the default: 8565, NTSC 8562). Best said before the machine runs;
    /// colours seen so far are drawn as the new chip draws them. `Video::OldNtsc` has an
    /// old one only.
    pub fn set_old_vic(&mut self, old: bool) {
        self.old_vic = old || self.video == Video::OldNtsc;
        self.coll = None;
    }

    /// Make it a PAL machine (the default) or an American one, before it runs and before
    /// a drive is attached or sound is recorded.
    pub fn set_video(&mut self, video: Video) -> Result<(), String> {
        if self.clock > RESET_CYCLES || self.drive.is_some() || self.sid.audio.is_some() {
            return Err("PAL or NTSC has to be said right after power-on".into());
        }
        self.video = video;
        self.set_old_vic(self.old_vic);
        self.vl = VicLines::new(video);
        self.start_line();
        self.cia1.tod = Tod::new(video);
        self.cia2.tod = Tod::new(video);
        self.sid.clock_hz = video.clock_hz() as u32;
        self.picture = vec![0; PIC_W * video.picture_height()];
        Ok(())
    }

    /// PAL or NTSC.
    pub fn video(&self) -> Video {
        self.video
    }

    pub fn irq_line(&self) -> bool {
        (self.vic_latch & self.vic_enable & 0x0f) != 0 || self.cia1.ir || self.reu.as_ref().is_some_and(|r| r.irq)
    }

    /// An NMI edge (CIA2's line falling) the CPU has not taken yet; taking it clears it.
    pub fn take_nmi(&mut self) -> bool {
        std::mem::replace(&mut self.nmi_at, u64::MAX) != u64::MAX
    }

    fn is_badline(&self, line: u16) -> bool {
        self.den_latch && (0x30..=0xf7).contains(&line) && (line & 7) == (self.vic[0x11] & 7) as u16
    }

    /// Let the CIAs catch up with the clock, every change of their interrupt lines noted
    /// at its own cycle.
    pub(crate) fn sync_cias(&mut self) {
        let (from, to) = (self.cia_clock, self.clock);
        self.cia_clock = to;
        // The TOD ticks of both CIAs draw from one generator, so they are taken in clock
        // order, as VICE's alarms are (CIA 1 first on a tie); each CIA runs its cycles up
        // to its tick first. A tick due at cycle k comes before that cycle runs.
        let (mut t1, mut t2) = (from, from);
        loop {
            match (self.cia1.tod_due(to), self.cia2.tod_due(to)) {
                (Some(d1), d2) if d2.is_none_or(|d2| d1 <= d2) => {
                    t1 = self.run_cia1(t1, d1);
                    self.cia1.tod_tick(&mut self.rng);
                }
                (_, Some(d2)) => {
                    t2 = self.run_cia2(t2, d2);
                    self.cia2.tod_tick(&mut self.rng);
                }
                _ => break,
            }
        }
        self.run_cia1(t1, to);
        self.run_cia2(t2, to);
    }

    /// CIA 1's cycles from `t` up to `until`; returns where it stands.
    fn run_cia1(&mut self, mut t: u64, until: u64) -> u64 {
        while t < until {
            let (run, events) = self.cia1.tick(until - t);
            t += run;
            if events & (LINE_LOW | LINE_HIGH) != 0 {
                self.irq_note(t - 1);
            }
        }
        t
    }

    /// CIA 2's cycles from `t` up to `until`; returns where it stands.
    fn run_cia2(&mut self, mut t: u64, until: u64) -> u64 {
        while t < until {
            let (run, events) = self.cia2.tick(until - t);
            t += run;
            if events & LINE_EDGE != 0 && self.nmi_at == u64::MAX {
                self.nmi_at = t - 1;
            }
        }
        t
    }

    /// The interrupt sources changed: note since when the IRQ line is low. `when` is the
    /// first cycle a newly low line counts from (or the first high one).
    ///
    /// VICE's CIAs catch up only after a stall of the CPU, while its VIC runs in it. So of a
    /// timer's and a VIC interrupt that both begin in one stall VICE notes the VIC's, also
    /// when the timer's came first, and the CPU can enter the handler an instruction later
    /// than from the timer's alone. (A real 6510 sees one line that is low since the first;
    /// followed here because everything is compared with VICE.)
    fn irq_changed(&mut self, when: u64) {
        self.sync_cias();
        if self.stall_from != u64::MAX && self.vic_latch & self.vic_enable & 0x0f != 0 {
            if self.irq_at >= self.stall_from {
                self.irq_at = when;
            }
            self.stall_from = u64::MAX;
        }
        self.irq_note(when);
    }

    fn irq_note(&mut self, when: u64) {
        if !self.irq_line() {
            if self.irq_at != u64::MAX {
                self.irq_was = (self.irq_at, when);
            }
            self.irq_at = u64::MAX;
        } else if self.irq_at == u64::MAX {
            self.irq_at = when;
        }
    }

    /// The raster compare in cycle `when`, the counter at `raster`: from no match to a
    /// match latches the interrupt (VICE `vicii-cycle.c`, every cycle; here only when the
    /// counter or the compare value changes, the only times the answer can change).
    fn raster_compare(&mut self, raster: u16, when: u64) {
        let m = raster == self.raster_cmp;
        if m && !self.raster_match {
            self.vic_latch |= 1;
            self.irq_changed(when);
        }
        self.raster_match = m;
    }

    /// A store changed CIA 1's ports: is the light pen's line, PB4, low now? Then the pen
    /// triggers in the VIC's next cycle, once a frame (VICE `cia1_internal_lightpen_check`,
    /// `vicii_trigger_light_pen_internal`).
    fn pen_line(&mut self) {
        self.pen_low = self.cia1_lines().1 & 0x10 == 0;
        if !self.pen_low {
            return;
        }
        let lines = self.video.lines_per_frame();
        let (line, c) = match self.line_cycle + 1 {
            c if c == self.video.cycles_per_line() => ((self.line + 1) % lines, 0),
            c => (self.line, c),
        };
        if line == 0 && c == 1 {
            return; // the frame begins in that cycle: `pen_frame`
        }
        if std::mem::replace(&mut self.pen_done, true) {
            return;
        }
        let raster = if line == 0 && c == 0 { lines - 1 } else { line };
        if raster == lines - 1 && c > 0 {
            return; // nothing is latched in the last line, except in its first cycle
        }
        // half the X coordinate of the cycle's first pixel, and one more on the new chips,
        // two on the old
        let x = crate::vicdraw::xpos(c as usize, self.video) / 2 + 1 + self.old_vic as u16;
        self.pen_latch(x as u8, raster, self.clock + 1, self.video != Video::OldNtsc);
    }

    fn pen_latch(&mut self, x: u8, raster: u16, when: u64, interrupt: bool) {
        self.pen = (x, raster as u8);
        if interrupt {
            self.vic_latch |= 8;
            self.irq_changed(when);
        }
    }

    /// The frame begins (line 0's second cycle): the pen can trigger again, and does at
    /// once while its line is low (also from the fire button in port 1). Only this raises the
    /// 6567R56A's interrupt.
    fn pen_frame(&mut self, when: u64) {
        self.pen_low = self.cia1_lines().1 & 0x10 == 0;
        self.pen_done = self.pen_low;
        if self.pen_low {
            self.pen_latch(if self.video == Video::Ntsc { 0xd5 } else { 0xd1 }, 0, when, true);
        }
    }

    /// The compare due (`raster_due`), if its cycle has come; `line_start` is when the
    /// line it falls in began (in line 0's first cycle the counter still reads 311).
    fn raster_due_now(&mut self, line: u16, line_start: u64) {
        let t = self.raster_due;
        if t > self.clock || t < line_start || t >= line_start + self.video.cycles_per_line() {
            return;
        }
        self.raster_due = u64::MAX;
        let raster = if line == 0 && t == line_start { self.video.lines_per_frame() - 1 } else { line };
        self.raster_compare(raster, t);
        if line == 0 && t == line_start {
            self.raster_due = t + 1;
            self.raster_due_now(line, line_start);
        } else if line == 0 && t == line_start + 1 {
            self.pen_frame(t);
        }
    }

    /// The last drawn picture: PIC_W × PIC_H colour indices (NTSC: `Video::picture_height`).
    pub fn picture(&self) -> &[u8] {
        &self.picture
    }

    /// Let the CPU do `n` cycles without bus accesses of its own (py65 mode, which has no
    /// per-cycle bus; a stopped CPU). More time passes when the VIC stops the CPU: while BA
    /// is low (`VicLines::ba`) every cycle counts as a read and waits.
    pub fn tick(&mut self, n: u64) {
        let mut left = n;
        while left > 0 {
            let c = self.line_cycle;
            while c >= self.vl.spr_check {
                self.sprite_check();
            }
            let ahead = self.vl.ba >> c; // bit 0: this cycle
            if ahead & 1 != 0 {
                self.stall(ahead, c);
                continue;
            }
            // run to the next BA-low cycle, the sprite check or the line end
            let mut limit = (ahead.trailing_zeros() as u64).min(self.video.cycles_per_line() - c);
            if c < self.vl.spr_check {
                limit = limit.min(self.vl.spr_check - c);
            }
            let run = left.min(limit);
            left -= run;
            self.cpu_ran(run);
            self.advance(run);
        }
        self.sync_cias();
    }

    /// BA is low and the CPU wants to read: wait to the end of this run of BA-low cycles
    /// (or of the line). `ahead` is the BA map from cycle `c` on.
    fn stall(&mut self, ahead: Ba, c: u64) {
        let wait = ((!ahead).trailing_zeros() as u64).min(self.video.cycles_per_line() - c);
        self.stolen += wait;
        self.advance(wait);
    }

    /// The CPU's next cycle is a read: if BA is low, wait until it is high.
    fn wait_for_ba(&mut self) {
        let start = self.clock;
        loop {
            let c = self.line_cycle;
            while c >= self.vl.spr_check {
                self.sprite_check();
            }
            let ahead = self.vl.ba >> c;
            if ahead & 1 == 0 {
                break;
            }
            if self.clock == start {
                // the CIAs' ticks before the stall happen first, so `tod.next` below is
                // the tick that can fall into it
                self.sync_cias();
                self.stall_from = start;
            }
            self.stall(ahead, c);
        }
        let end = self.clock;
        if end > start {
            self.stall_from = u64::MAX;
            for cia in [&mut self.cia1, &mut self.cia2] {
                if (start..=end).contains(&cia.tod.next) {
                    cia.tod.deferred = Some(end);
                }
            }
        }
    }

    /// A CPU access in exact mode, before it happens: a read first waits while BA is low
    /// (a write goes through); the access is then this cycle's. A badline that the last
    /// write began has its fetches made here: the CPU is about to read its next opcode,
    /// and the VIC's first three cycles take their colour from the RAM at that address
    /// (VICE's `ram_base_phi2[reg_pc]`: RAM even where a ROM or I/O is visible).
    #[inline(always)]
    fn cpu_access(&mut self, addr: u16, write: bool) {
        if !write {
            if let Some((c, at)) = self.vl.late.take() {
                let v = self.ram[addr as usize];
                self.late_badline(c, at, v);
            }
            self.wait_for_ba();
            if self.dma & DMA_NOW != 0 {
                self.run_dma(addr);
            }
        } else {
            while self.line_cycle >= self.vl.spr_check {
                self.sprite_check();
            }
        }
        let c = &mut self.cpu_cycles;
        *c = [c[1], c[2], self.clock];
    }

    /// Plug in a RAM expansion of this many KB (0: take it out).
    pub fn set_reu(&mut self, kb: usize) -> Result<(), String> {
        self.reu = if kb == 0 { None } else { Some(Box::new(Reu::new(kb)?)) };
        self.dma = 0;
        self.irq_changed(self.clock);
        Ok(())
    }

    /// The RAM expansion, if there is one.
    pub fn reu(&mut self) -> Option<&mut Reu> {
        self.reu.as_deref_mut()
    }

    /// Plug a cartridge or a memory expansion into the port, or pull out what is there.
    /// `C64::set_cart` also lets the CPU begin with it, as after switching on.
    pub fn set_cart(&mut self, cart: Option<Cart>) {
        self.vic_catch_up();
        self.cart = cart.map(Box::new);
        self.remap();
    }

    /// What the CPU reads where the expansion port is mapped.
    #[inline(never)]
    fn cart_read(&mut self, addr: u16) -> u8 {
        let (under, clock) = (self.ram[addr as usize], self.clock);
        let v = self.cart.as_mut().and_then(|c| c.read(addr, under, clock));
        v.unwrap_or_else(|| self.phi1_byte())
    }

    /// A CPU write to memory (not to the I/O chips) with something in the port; returns
    /// whether the RAM gets it.
    #[inline(never)]
    fn cart_write(&mut self, addr: u16, v: u8) -> bool {
        let mapped = self.map[(addr >> 12) as usize] == Page::Cart;
        if self.clock >= self.vl.due {
            self.vic_catch_up();
        }
        self.cart.as_mut().is_none_or(|c| addr < 0x1000 || c.write(addr, v, mapped, self.clock))
    }

    /// A CPU access to $DE00-$DFFF (or a write to $D100) with something in the port: the
    /// VIC has read what it reads by now, and the memory map can be another one afterwards.
    #[inline(never)]
    fn cart_io(&mut self, access: impl FnOnce(&mut Cart, u8) -> Option<u8>) -> Option<u8> {
        self.vic_catch_up();
        let open = self.phi1_byte();
        let c = self.cart.as_deref_mut()?;
        let lines = c.lines();
        let v = access(c, open);
        if c.lines() != lines {
            self.remap();
        }
        v
    }

    /// A write in the expansion port's part of the I/O area; true if nobody else gets it.
    fn cart_takes(&mut self, addr: u16, v: u8) -> bool {
        let extra = self.cart.as_ref().is_some_and(|c| c.takes_ram());
        if addr >= 0xde00 {
            self.cart_io(|c, _| {
                c.io_write(addr, v);
                None
            });
        } else if extra && let Some(c) = &mut self.cart {
            c.d100_write(v);
            return true;
        }
        false
    }

    /// The RAM expansion's transfer, before the CPU's read of `pc`.
    #[cold]
    #[inline(never)]
    fn run_dma(&mut self, pc: u16) {
        if let Some(l) = &mut self.write_log {
            l.poked = self.dma & DMA_BY_POKE != 0;
        }
        self.dma = 0;
        if let Some(mut r) = self.reu.take() {
            r.transfer(self, pc);
            self.reu = Some(r);
            self.irq_changed(self.clock);
        }
    }

    /// One cycle of a transfer is over: whether the VIC has the next one.
    pub(crate) fn dma_cycle(&mut self, pc: u16) -> bool {
        // where sprite 0's DMA begins, BA falls late: the unit still gets that cycle (VICE
        // looks at the same cycle for NTSC)
        let late = self.line_cycle == 53
            && self.vic[0x15] & 1 != 0
            && self.vic[1] == self.line as u8
            && self.vl.dma & 1 == 0;
        self.advance(1);
        self.dma_ba(pc) && !late
    }

    /// Wait until the VIC gives the bus back; one cycle at least.
    pub(crate) fn dma_wait(&mut self, pc: u16) {
        loop {
            self.advance(1);
            self.stolen += 1;
            if !self.dma_ba(pc) {
                break;
            }
        }
    }

    fn dma_ba(&mut self, pc: u16) -> bool {
        if let Some((c, at)) = self.vl.late.take() {
            let v = self.ram[pc as usize];
            self.late_badline(c, at, v);
        }
        while self.line_cycle >= self.vl.spr_check {
            self.sprite_check();
        }
        self.vl.ba >> self.line_cycle & 1 != 0
    }

    /// A transfer reads as the CPU does, but $00 and $01 are RAM.
    pub(crate) fn dma_read(&mut self, addr: u16) -> u8 {
        match self.map[(addr >> 12) as usize] {
            Page::Io => self.io_read(addr),
            Page::Ram => self.ram[addr as usize],
            Page::Cart => self.cart_read(addr),
            _ => self.peek(addr),
        }
    }

    pub(crate) fn dma_write(&mut self, addr: u16, v: u8) {
        if self.write_log.is_some() {
            self.log_write(addr, v, true);
        }
        if addr < 2 {
            self.vic_catch_up();
            self.ram[addr as usize] = v;
        } else {
            self.store(addr, v);
        }
    }

    /// The CPU writes while a transfer waits. One that waits for $FF00 begins after this
    /// write; when that was the first write of a read-modify-write instruction, its second
    /// comes too late (returns true).
    #[cold]
    #[inline(never)]
    fn write_before_dma(&mut self, addr: u16) -> bool {
        if self.dma & DMA_AT_FF00 != 0 {
            if addr == 0xff00 {
                self.dma = DMA_NOW | DMA_BY_FF00;
            }
            return false;
        }
        self.dma & DMA_BY_FF00 != 0
    }

    /// The CPU runs `run` cycles from now on.
    #[inline(always)]
    fn cpu_ran(&mut self, run: u64) {
        let (t, c) = (self.clock, &mut self.cpu_cycles);
        *c = match run {
            1 => [c[1], c[2], t],
            2 => [c[2], t, t + 1],
            _ => [t + run - 3, t + run - 2, t + run - 1],
        };
    }

    /// Move the raster on by `k` cycles, at most to the end of the line.
    fn advance(&mut self, k: u64) {
        self.clock += k;
        self.line_cycle += k;
        if self.line_cycle >= self.vl.event_at {
            self.line_events();
        }
        if self.raster_due <= self.clock {
            self.raster_due_now(self.line, self.clock - self.line_cycle);
        }
        let len = self.video.cycles_per_line();
        if self.line_cycle < len {
            return;
        }
        self.end_line();
        self.line_cycle -= len;
        self.line += 1;
        if self.line == self.video.lines_per_frame() {
            self.line = 0;
            self.frame += 1;
            if let Some(d) = &mut self.drive {
                d.vsync_hook(self.clock - self.line_cycle); // VICE 3.10 runs its drives here
            }
            self.den_latch = false;
            std::mem::swap(&mut self.vl.cur, &mut self.vl.last);
        }
        if self.line == 0x30 {
            self.den_latch = self.vic[0x11] & 0x10 != 0;
        }
        // the counter takes the line's number in its first cycle (line 0: in its second)
        let start = self.clock - self.line_cycle;
        if self.line == 0 {
            self.raster_due = self.raster_due.min(start + 1);
        } else {
            self.raster_compare(self.line, start);
        }
        if self.raster_due <= self.clock {
            self.raster_due_now(self.line, start);
        }
        self.start_line();
    }

    /// Put the disk of that name (`Drive1541::shelve`) into the drive now, or take the one
    /// in it out (None). Reading works again after about 1.8 s of machine time.
    pub fn change_disk(&mut self, name: Option<&str>) -> Result<(), String> {
        let clock = self.clock;
        let d = self.drive.as_mut().ok_or("there is no drive to change disks in")?;
        d.execute(clock);
        d.change(name)
    }

    /// Type PETSCII keys through the KERNAL's keyboard buffer as VICE's `kbdbuf_feed` does:
    /// queued, and up to 10 at a time go into the buffer when it is empty (now, and at
    /// each frame start), so nothing the program has not read yet is overwritten. None go
    /// in within the first second (`KEYS_FROM`; VICE waits as long for the KERNAL to set its buffer up).
    /// With no bytes nothing happens.
    pub fn queue_keys(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.key_queue.extend(bytes);
        self.flush_keys();
    }

    fn flush_keys(&mut self) {
        if self.key_queue.is_empty() || self.ram[0xc6] != 0 || self.clock < self.video.clock_hz() {
            return;
        }
        let n = self.key_queue.len().min(10);
        for i in 0..n {
            let k = self.key_queue.pop_front().unwrap_or(0);
            self.log_outside(0x277 + i as u16, k);
            self.ram[0x277 + i] = k;
        }
        self.log_outside(0xc6, n as u8);
        self.ram[0xc6] = n as u8;
    }

    /// Start of a raster line: badline, video counter, sprite counters; the line's record
    /// starts with the registers as they are now.
    fn start_line(&mut self) {
        let line = self.line;
        let badline = self.is_badline(line);
        let vl = &mut self.vl;
        if line == 0 {
            vl.vcbase = 0;
        }
        vl.badline = badline;
        vl.vc = vl.vcbase;
        vl.spr_check = self.video.sprite_check();
        vl.c58_done = false;
        vl.disp_done = false;
        vl.ba = std::mem::take(&mut vl.ba_next) as Ba;
        if badline && self.badlines {
            vl.ba |= BADLINE_BA;
        }
        if badline {
            vl.display = true;
        }
        vl.matrix_due = badline;
        vl.matrix_open = 0;
        vl.event_at = if badline { MATRIX_CYCLE } else { u64::MAX };
        vl.gcol = 0;
        vl.g_due = GFX_CYCLE;
        vl.due = vl.due.min(self.clock + GFX_CYCLE);
        vl.vmli = 0;
        // cycles 15/16: sprite data counters advance (by 3 when the expansion flip-flop is set)
        for n in 0..8 {
            let bit = 1 << n;
            if vl.ff & bit != 0 {
                vl.mcbase[n] = (vl.mcbase[n] + 3) & 63;
            }
            if vl.mcbase[n] == 63 {
                vl.dma &= !bit; // the display ends only in cycle 58, if the sprite did not restart
            }
        }
        if line == 0 {
            self.flush_keys();
        }
        let vl = &mut self.vl;
        let rec = &mut vl.rec;
        rec.regs.copy_from_slice(&self.vic[..0x2f]);
        rec.nw = 0;
        rec.matrix = 0;
        rec.idle = 0;
        rec.border = vl.border;
        rec.spr_on = vl.next_on;
        rec.spr = vl.next;
    }

    /// What happens at fixed cycles of a line: a badline's row counter reset and character
    /// fetches (`MATRIX_CYCLE`).
    fn line_events(&mut self) {
        self.vl.event_at = u64::MAX;
        if self.vl.matrix_due {
            self.vl.matrix_due = false;
            self.vl.rc = 0;
            self.fetch_matrix(0, 0, self.vl.matrix_open);
        }
    }

    /// The c-accesses of a badline: the matrix codes and colours of columns `first` on, into
    /// the buffer from index `at` on (`at` < `first` on a line that was idle before the
    /// badline began: the VIC counts only the characters it fetched). The CPU is stopped
    /// while they happen, so they are all made at once, when the first is due. Columns
    /// before `open` (a badline that began in the middle of the line: the three cycles in
    /// which the VIC does not have the bus yet) read $FF, with the low half of what the CPU
    /// has on the bus as their colour.
    fn fetch_matrix(&mut self, first: usize, at: usize, open: usize) {
        let matrix = ((self.vic[0x18] >> 4) as u16) * 0x400;
        let bank = self.vic_bank();
        self.vl.rec.matrix = 0x10000 | (bank + matrix + (self.vl.vc & 0x3ff)) as u32;
        for (i, j) in (first..40).zip(at..40) {
            let cell = (self.vl.vc + j as u16) & 0x3ff;
            (self.vl.codes[j], self.vl.colors[j]) = if i < open {
                (0xff, self.vl.bus_colour)
            } else {
                (self.vic_fetch(1, bank, matrix + cell), self.color[cell as usize] & 15)
            };
            if self.fetch_log.is_some() {
                let what = Fetched::Matrix { j: j as u8, color: self.vl.colors[j], open: i < open };
                let at = self.clock - self.line_cycle + MATRIX_CYCLE + i as u64;
                self.log_fetch(at, what, 1, matrix + cell, self.vl.codes[j]);
            }
        }
    }

    /// After a write to $D011 (seen by the VIC from the next cycle on): the line can
    /// become a badline in the middle, or stop being one before its fetches begin.
    fn badline_changed(&mut self) {
        if self.line_cycle + 1 == self.video.cycles_per_line() {
            return; // the VIC's next cycle is the next line's: `start_line`
        }
        let now = self.is_badline(self.line);
        if now == self.vl.badline {
            return;
        }
        let c = self.line_cycle;
        let stalls = self.badlines;
        if now {
            // the g-access of the next cycle is made before the VIC sees the badline
            self.gfx_to(c + 1);
        }
        let vl = &mut self.vl;
        vl.badline = now;
        let rest = !0 << (c + 1);
        if now {
            vl.display = true;
            if stalls {
                vl.ba |= BADLINE_BA & rest;
            }
            vl.late = Some((c, vl.vmli)); // the fetches: `late_badline`, when the instruction is over
            return;
        }
        vl.ba &= !(BADLINE_BA & rest);
        if vl.matrix_due {
            if c + 1 == MATRIX_CYCLE {
                vl.rc = 0; // the row counter was reset a cycle before the first fetch
            }
            vl.matrix_due = false;
            vl.event_at = u64::MAX;
        }
    }

    /// The fetches of a badline that a write in cycle `c` of the line has just begun; `at`
    /// is where in the matrix buffer the first goes, `bus` the RAM byte at the CPU's next
    /// opcode (RAM under a ROM too, as in VICE). Before the first fetch cycle it is a whole badline.
    /// After it the row counter is not reset any more and the characters already passed are
    /// not fetched; those in the first three cycles of BA read $FF.
    fn late_badline(&mut self, c: u64, at: usize, bus: u8) {
        self.vl.bus_colour = bus & 15;
        let open = ((c + 4).saturating_sub(MATRIX_CYCLE) as usize).min(40);
        if c + 1 < MATRIX_CYCLE {
            self.vl.matrix_due = true;
            self.vl.matrix_open = open;
            self.vl.event_at = MATRIX_CYCLE;
        } else if c + 1 < MATRIX_CYCLE + 40 {
            self.fetch_matrix((c + 1 - MATRIX_CYCLE) as usize, at, open);
        }
    }

    /// Make the line's g-accesses up to and including line cycle `c` (the chip's cycles
    /// 16-55), each with the registers and bank of its own cycle: called before anything
    /// that could change what a later one reads (a VIC or CIA 2 register, RAM).
    fn gfx_to(&mut self, c: u64) {
        while self.vl.g_due <= c {
            let col = self.vl.gcol;
            let start = self.clock - self.line_cycle;
            // the video mode as it was in the cycle before
            let now = self.vic[0x11];
            let before = if self.vl.d011_at == start + GFX_CYCLE + col as u64 - 1 { self.vl.d011_old } else { now };
            let idle = !self.vl.display;
            let a = if idle {
                self.vl.rec.idle |= 1 << col;
                let mode = if self.old_vic { now } else { before };
                if mode & 0x40 != 0 { 0x39ff } else { 0x3fff }
            } else {
                let (vl, d018) = (&mut self.vl, self.vic[0x18] as u16);
                let (row, code) = ((vl.vc + vl.vmli as u16) & 0x3ff, vl.codes[vl.vmli] as u16);
                let rc = vl.rc as u16;
                vl.vmli += 1;
                let address = |mode: u8| {
                    let a = if mode & 0x20 != 0 { (d018 & 8) << 10 | row << 3 } else { (d018 & 0xe) << 10 | code << 3 } | rc;
                    if mode & 0x40 != 0 { a & 0x39ff } else { a }
                };
                let mut a = address(before);
                if self.old_vic && now != before {
                    // the 6569 has the new mode already, but leaves the bitmap one a cycle
                    // later; from RAM to the character ROM the low byte is the old address's
                    a = address(now | before & 0x20);
                    if (now ^ before) & 0x20 != 0 {
                        let (from, to) = (address(before), address(now));
                        let rom = |a: u16| self.vic_bank() & 0x4000 == 0 && a & 0x3000 == 0x1000;
                        if !rom(from) && rom(to) {
                            a = from & 0xff | to & 0x3f00;
                        }
                    }
                }
                a
            };
            let byte = self.vic_read(a);
            if self.fetch_log.is_some() {
                let what = Fetched::Graphic { col: col as u8, idle };
                self.log_fetch(start + GFX_CYCLE + col as u64, what, 0, a, byte);
            }
            let vl = &mut self.vl;
            vl.rec.gfx[col] = byte;
            vl.gcol += 1;
            vl.g_due = if vl.gcol < 40 { GFX_CYCLE + vl.gcol as u64 } else { u64::MAX };
        }
        self.set_due();
    }

    /// Make the sprite fetches due up to and including clock `t`: each reads its pointer
    /// and data with the registers and bank of its own cycle.
    fn sprites_to(&mut self, t: u64) {
        while self.vl.s_done < 8 && self.vl.s_line + self.video.sprite_fetch() + 2 * self.vl.s_done as u64 <= t {
            let n = self.vl.s_done;
            // without DMA the shift register gets what is on the bus: the CPU's last access
            // to a VIC register in the second halves (else $FF), the idle byte at $3FFF in
            // the first
            let mut data = [self.vl.s_bus[2 * n], self.vic_read(0x3fff), self.vl.s_bus[2 * n + 1]];
            if self.vl.s_dma & (1 << n) != 0 {
                let screen = ((self.vic[0x18] >> 4) as u16) * 0x400;
                let ptr = self.vic_read(screen + 0x3f8 + n as u16) as u16 * 64;
                let mc = self.vl.s_mc[n] as u16;
                for (i, d) in data.iter_mut().enumerate() {
                    *d = self.vic_fetch(i & 1 ^ 1, self.vic_bank(), ptr + ((mc + i as u16) & 63));
                }
                let late = n == 0 && self.vl.s_late0;
                if late {
                    data[0] = self.vl.s_bus[0];
                }
                if self.fetch_log.is_some() {
                    let at = self.vl.s_line + self.video.sprite_fetch() + 2 * n as u64;
                    self.log_fetch(at, Fetched::Pointer { n: n as u8 }, 0, screen + 0x3f8 + n as u16, (ptr / 64) as u8);
                    for (i, d) in data.iter().enumerate() {
                        let what = Fetched::Sprite { n: n as u8, i: i as u8, bus: late && i == 0 };
                        self.log_fetch(at, what, i & 1 ^ 1, ptr + ((mc + i as u16) & 63), *d);
                    }
                }
            }
            self.vl.next[n] = data;
            self.vl.s_done += 1;
        }
        self.set_due();
    }

    /// The CPU's access to a VIC register in this cycle put `v` on the VIC's bus: a sprite
    /// fetch without DMA in the same cycle gets it (made already or not).
    #[inline(always)]
    fn vic_accessed(&mut self, v: u8) {
        let k = self.sprite_cycle();
        let vl = &mut self.vl;
        if k < 16 {
            vl.s_bus[k] = v;
            if vl.s_done > k / 2 && vl.s_dma & (1 << (k / 2)) == 0 {
                vl.next[k / 2][k % 2 * 2] = v;
            }
        }
    }

    /// How many cycles after sprite 0's pointer fetch (this line's or the last one's).
    #[inline(always)]
    fn sprite_cycle(&self) -> usize {
        let (c, from) = (self.line_cycle, self.video.sprite_fetch());
        (if c >= from { c - from } else { c + self.video.cycles_per_line() - from }) as usize
    }

    fn set_due(&mut self) {
        let fetch = self.video.sprite_fetch();
        let vl = &mut self.vl;
        let g = (self.clock - self.line_cycle).saturating_add(vl.g_due);
        let s = if vl.s_done < 8 { vl.s_line + fetch + 2 * vl.s_done as u64 } else { u64::MAX };
        vl.due = g.min(s);
    }

    /// What the VIC reads in the first half of this cycle: a g-access, a sprite pointer or
    /// data byte, a DRAM refresh or the idle byte at $3FFF (VICE's `last_read_phi1`).
    fn phi1_byte(&mut self) -> u8 {
        let k = self.line_cycle;
        if (GFX_CYCLE..GFX_CYCLE + 40).contains(&k) {
            self.gfx_to(k);
            return self.vl.rec.gfx[(k - GFX_CYCLE) as usize];
        }
        if (10..15).contains(&k) {
            // five refreshes per line from $3FFF down, restarting with the frame
            // an 8-bit counter: it wraps (VICE vicii-fetch.c)
            let r = 0xffu8.wrapping_sub((5 * self.line as u32 + (k as u32 - 10)) as u8);
            return self.vic_read(0x3f00 | r as u16);
        }
        // sprite n: pointer in cycle 57 + 2n, data in the next (3-7 in the next line)
        let n = self.sprite_cycle();
        if n < 16 {
            self.sprites_to(self.clock);
            let s = n / 2;
            if n & 1 == 0 {
                let screen = ((self.vic[0x18] >> 4) as u16) * 0x400;
                return self.vic_read(screen + 0x3f8 + s as u16);
            }
            if self.vl.s_dma & (1 << s) != 0 {
                return self.vl.next[s][1];
            }
        }
        self.vic_read(0x3fff)
    }

    /// Make every VIC fetch due by now (before a write that could change what it reads).
    fn vic_catch_up(&mut self) {
        self.gfx_to(self.line_cycle);
        self.sprites_to(self.clock);
    }

    /// The chip's cycle 58: the row counter (and with it the idle state). Runs before a
    /// write in this line's last cycles that could change it (`io_write`), else at the end
    /// of the line.
    fn cycle58(&mut self) {
        if self.vl.c58_done {
            return;
        }
        self.vl.c58_done = true;
        while self.vl.spr_check != u64::MAX {
            self.sprite_check();
        }
        self.gfx_to(self.video.cycles_per_line());
        {
            let vl = &mut self.vl;
            let vc_end = (vl.vc + vl.vmli as u16) & 0x3ff;
            if vl.rc == 7 {
                vl.vcbase = vc_end;
                if !vl.badline {
                    vl.display = false;
                }
            }
            if vl.display {
                vl.rc = (vl.rc + 1) & 7;
            }
        }
    }

    /// Sprites being fetched whose Y matches this line are displayed from now on, those
    /// not fetched any more are not: in the same cycle (`Video::display_check`; NTSC, but
    /// for the first chip: in the next one). Runs when `cycle58` does.
    fn display_check(&mut self) {
        self.cycle58();
        let (line, v) = (self.line, &self.vic);
        let vl = &mut self.vl;
        if std::mem::replace(&mut vl.disp_done, true) {
            return;
        }
        for n in 0..8 {
            let bit = 1 << n;
            if vl.dma & bit == 0 {
                vl.disp &= !bit;
            } else if v[0x15] & bit != 0 && v[2 * n + 1] == line as u8 {
                vl.disp |= bit;
            }
        }
    }

    /// End of a raster line: sprite data fetched for the next line; the line is recorded,
    /// and with `collisions` drawn at once.
    fn end_line(&mut self) {
        let (line, len) = (self.line, self.video.cycles_per_line() as usize);
        self.display_check();
        self.sprites_to(self.clock - 1);
        let vl = &mut self.vl;
        vl.next_on = vl.disp;
        vl.rec.codes = vl.codes;
        vl.rec.colors = vl.colors;
        vl.rec.spr_next = vl.next;
        vl.rec.spr_on_next = vl.next_on;
        vl.border = Border::after_line(line, &vl.rec, len);
        let rec = vl.rec;
        vl.cur[line as usize] = rec;
        if self.collisions {
            let d = self.coll.get_or_insert_with(|| Box::new(Draw::new(&rec, self.old_vic, self.video)));
            d.collide(line, &rec);
            let (ss, _) = d.found(self.coll_done.max(self.ss_skip), len);
            let (_, sb) = d.found(self.coll_done.max(self.sb_skip), len);
            self.collided(ss, sb);
        }
        self.coll_done = 0;
        self.ss_skip = self.ss_skip.saturating_sub(len);
        self.sb_skip = self.sb_skip.saturating_sub(len);
    }

    /// New collisions of this line (the bits, and the cycle that drew the first): the bits
    /// latch, and an empty register that gets one raises the collision interrupt, in the
    /// cycle of the draw.
    fn collided(&mut self, (ss, ss_at): (u8, usize), (sb, sb_at): (u8, usize)) {
        let start = self.clock - self.line_cycle;
        let raise_ss = ss != 0 && self.coll_ss == 0;
        let raise_sb = sb != 0 && self.coll_sb == 0;
        self.coll_ss |= ss;
        self.coll_sb |= sb;
        if raise_ss {
            self.vic_latch |= 4;
        }
        if raise_sb {
            self.vic_latch |= 2;
        }
        // the enabled one that came first pulls the line
        let when = |raised: bool, bit: u8, at: usize| if raised && self.vic_enable & bit != 0 { at } else { usize::MAX };
        let at = when(raise_ss, 4, ss_at).min(when(raise_sb, 2, sb_at));
        if at != usize::MAX {
            self.irq_changed(start + at as u64);
        }
    }

    /// An instruction ends: could a collision interrupt have come in it? The line is drawn
    /// when it ends, so ask for the draws up to now.
    #[inline(always)]
    fn collision_irq(&mut self) {
        let waits = if self.coll_ss == 0 { 4 } else { 0 } | if self.coll_sb == 0 { 2 } else { 0 };
        if self.vic_enable & waits != 0 && self.collisions {
            self.collisions_for_irq();
        }
    }

    #[cold]
    fn collisions_for_irq(&mut self) {
        if self.coll.as_ref().is_some_and(|d| !d.no_sprite(self.vl.disp)) {
            self.collisions_to_now();
        }
    }

    /// A read of $D01E/$D01F in the middle of a line: VICE sets the collision bits as it
    /// draws the pixels, and the draw of a cycle comes before the CPU's access in it. r65
    /// draws a line when it ends, so here the line so far is replayed on a copy of the
    /// pipeline, with the fetches made up to now, and the draws of cycles up to this one
    /// are counted.
    fn collisions_to_now(&mut self) {
        let k = self.line_cycle as usize;
        if !self.collisions || k < self.coll_done {
            return;
        }
        self.late_checks();
        self.vic_catch_up();
        let vl = &self.vl;
        let mut rec = vl.rec;
        if vl.s_line != self.clock - self.line_cycle {
            rec.spr[3..].copy_from_slice(&vl.next[3..]); // `sprite_check` has not done it yet
        }
        rec.codes = vl.codes;
        rec.colors = vl.colors;
        rec.spr_next = vl.next;
        rec.spr_on_next = vl.disp;
        let Some(coll) = &self.coll else { return };
        if coll.no_sprite(rec.spr_on_next) {
            self.coll_done = k + 1;
            return;
        }
        let mut d = coll.clone();
        d.collide(self.line, &rec);
        let (ss, _) = d.found(self.coll_done.max(self.ss_skip), k + 1);
        let (_, sb) = d.found(self.coll_done.max(self.sb_skip), k + 1);
        self.coll_done = k + 1;
        self.collided(ss, sb);
    }

    /// `cycle58` and `display_check`, if their cycles are over or it is this one: before a
    /// write that counts only from the next cycle on.
    fn late_checks(&mut self) {
        if self.line_cycle >= self.video.display_check() {
            self.display_check();
        } else if self.line_cycle >= C58_CYCLE {
            self.cycle58();
        }
    }

    /// Cycles 55 and 56 (NTSC: 56 and 57) on the chip: which sprites start being fetched
    /// (enabled and Y matches this line), and in 56 the Y expansion flip-flops of the sprites being
    /// fetched. Every sprite that is being fetched holds BA low around its fetch, late in
    /// this line or early in the next.
    fn sprite_check(&mut self) {
        let check = self.video.sprite_check();
        let first = self.vl.spr_check == check;
        let in_56 = self.vl.spr_check == 55;
        if first {
            self.sprites_to(u64::MAX - 1); // the last round's fetches are over by now
            // those of sprites 3-7 were made early in this line
            self.vl.rec.spr[3..].copy_from_slice(&self.vl.next[3..]);
        }
        let (line, v) = (self.line, self.vic);
        let stalls = self.badlines;
        let vl = &mut self.vl;
        let before = vl.dma;
        vl.spr_check = if first { check + 1 } else { u64::MAX };
        let ba = &SPRITE_BA[self.video as usize];
        if first {
            vl.s_line = self.clock - self.line_cycle;
            vl.s_done = 0;
            vl.s_late0 = false;
            vl.s_bus = [0xff; 16];
        }
        for n in 0..8 {
            let bit = 1 << n;
            if v[0x15] & bit != 0 && v[2 * n + 1] == line as u8 && vl.dma & bit == 0 {
                vl.dma |= bit;
                vl.mcbase[n] = 0;
                vl.ff |= bit;
                vl.s_late0 |= !first && n == 0;
            }
            if in_56 && vl.dma & v[0x17] & bit != 0 {
                vl.ff ^= bit;
            }
            if vl.dma & bit != 0 && stalls {
                vl.ba |= ba[n].0;
                vl.ba_next |= ba[n].1;
            }
        }
        let began = vl.dma & !before;
        vl.s_mc = vl.mcbase;
        vl.s_dma = vl.dma;
        self.set_due();
        if self.fetch_log.is_some() {
            let at = self.clock - self.line_cycle + check + !first as u64;
            for n in (0..8).filter(|n| began >> n & 1 != 0) {
                self.log_fetch(at, Fetched::Begins { n }, 0, 0, v[2 * n as usize + 1]);
            }
        }
    }

    /// A $D017 write clears the Y expansion of the sprites in `bits`, whose flip-flops
    /// are low: they are set at once. The data counters advance in the chip's cycle 16
    /// (`start_line` did that already, with the flip-flop low): a write before it still
    /// moves them on this line, one in cycle 15 to a mix of the old and new counter
    /// ("sprite crunch", as in VICE's `d017_store`).
    fn expansion_cleared(&mut self, bits: u8) {
        let k = self.line_cycle;
        let vl = &mut self.vl;
        vl.ff |= bits;
        if k >= GFX_CYCLE {
            return;
        }
        for n in 0..8 {
            let bit = 1 << n;
            if bits & vl.dma & bit == 0 {
                continue;
            }
            let (base, mc) = (vl.mcbase[n], (vl.mcbase[n] + 3) & 63);
            vl.mcbase[n] = if k == GFX_CYCLE - 1 { (0x2a & (base & mc)) | (0x15 & (base | mc)) } else { mc };
            if vl.mcbase[n] == 63 {
                vl.dma &= !bit; // the display ends only in cycle 58, if the sprite did not restart
            }
        }
    }

    /// Start finding collisions (`collisions`) when a program first looks at them: the
    /// lines of the last frame are drawn at once (from the line on the beam a frame ago
    /// up to it), so a program that reads the registers every frame sees what the VIC
    /// would have latched; from then on every line is drawn as it ends.
    fn collisions_on(&mut self) {
        if self.collisions {
            return;
        }
        self.collisions = true;
        let (now, n) = (self.line as usize, self.video.lines_per_frame() as usize);
        let len = self.video.cycles_per_line();
        let vl = &self.vl;
        let prev = if now > 0 { now - 1 } else { n - 1 };
        // the line before loads sprites 0-2 and the graphics pipe, its own collisions
        // are older than a frame
        let mut d = Box::new(Draw::new(&vl.last[prev], self.old_vic, self.video));
        d.collide(prev as u16, &vl.last[prev]);
        let (mut ss, mut sb) = (0, 0);
        // when each register got its first bit (the end of that line): the interrupt
        // latched then, unless $D019 acknowledged it since
        let (mut ss_at, mut sb_at) = (None, None);
        let line_start = self.clock - self.line_cycle;
        for r in (now..n).chain(0..now) {
            let rec = if r < now { &vl.cur[r] } else { &vl.last[r] };
            d.collide(r as u16, rec);
            let back = if r < now { now - r } else { n - r + now } as u64;
            let end = (line_start + len).saturating_sub(back * len);
            if d.ss != 0 && ss == 0 {
                ss_at = Some(end);
            }
            if d.sb != 0 && sb == 0 {
                sb_at = Some(end);
            }
            ss |= d.ss;
            sb |= d.sb;
        }
        self.coll = Some(d);
        let latch = |first: Option<u64>, ack: u64, was: u8| was == 0 && first.is_some_and(|t| t > ack);
        if latch(ss_at, self.coll_ack_at[0], self.coll_ss) {
            self.vic_latch |= 4;
        }
        if latch(sb_at, self.coll_ack_at[1], self.coll_sb) {
            self.vic_latch |= 2;
        }
        self.coll_ss |= ss;
        self.coll_sb |= sb;
        if ss | sb != 0 {
            self.irq_changed(self.clock);
        }
    }

    /// Register value without side effects.
    fn io_value(&self, addr: u16) -> u8 {
        match addr {
            0xd100..=0xd1ff if self.cart.as_ref().is_some_and(|c| c.takes_ram()) => 0xff, // write only
            0xd000..=0xd3ff => {
                let r = addr & 0x3f;
                // line 0 takes its number only in its second cycle (as its raster
                // interrupt): in the first the counter still reads 311
                let y = if self.line == 0 && self.line_cycle == 0 { self.video.lines_per_frame() - 1 } else { self.line };
                match r {
                    0x11 => (self.vic[0x11] & 0x7f) | ((y >> 1) as u8 & 0x80),
                    0x12 => y as u8,
                    0x19 => {
                        self.vic_latch | 0x70 | if self.vic_latch & self.vic_enable & 0x0f != 0 { 0x80 } else { 0 }
                    }
                    0x1a => self.vic_enable | 0xf0,
                    0x13 => self.pen.0,
                    0x14 => self.pen.1,
                    0x1e => self.coll_ss,
                    0x1f => self.coll_sb,
                    0x16 => self.vic[0x16] | 0xc0,
                    0x18 => self.vic[0x18] | 0x01,
                    0x20..=0x2e => self.vic[r as usize] | 0xf0,
                    0x2f..=0x3f => 0xff,
                    _ => self.vic[r as usize],
                }
            }
            0xd400..=0xd7ff if addr & 0x1f < 0x19 => self.sid.regs[(addr & 0x1f) as usize],
            0xd400..=0xd7ff => self.sid.peek(self.clock, addr as u8),
            0xd800..=0xdbff => self.color[(addr & 0x3ff) as usize],
            0xdc00..=0xdcff => {
                let (a, b) = if addr & 0x0e == 0 { self.cia1_lines() } else { (0xff, 0xff) };
                self.cia1.value(addr, a, b)
            }
            0xdd00..=0xddff if addr & 0x0f == 0 => {
                // the lines as the drive last left them (a peek runs no drive code)
                let lines = self.drive.as_ref().map_or_else(|| self.iec_fast_lines(), |d| d.iec_lines());
                self.cia2_pa(lines)
            }
            0xdd00..=0xddff => self.cia2.value(addr, 0xff, 0xff),
            0xde00..=0xdfff => {
                let cart = self.cart.as_ref().and_then(|c| c.io_peek(addr));
                cart.unwrap_or_else(|| self.reu.as_ref().filter(|_| addr >= 0xdf00).map_or(0, |r| r.peek(addr)))
            }
            _ => 0,
        }
    }

    /// External levels on CIA1's ports: joysticks and the keyboard, in both directions.
    /// Low levels spread through pressed keys until nothing changes (so "ghost" keys
    /// appear as on the real matrix); a low level wins over an output driving high.
    fn cia1_lines(&self) -> (u8, u8) {
        let c = &self.cia1;
        let mut cols = (c.pra | !c.ddra) & self.joy2; // column lines, PA
        let mut drive_b = c.prb | !c.ddrb;
        // a timer output drives PB6/PB7 (and so the keyboard rows) in place of the port
        for (on, bit) in [(c.cra & 2 != 0, 0x40), (c.crb & 2 != 0, 0x80)] {
            if on {
                drive_b = (drive_b & !bit) | (c.pb67_out & bit);
            }
        }
        let mut rows = drive_b & self.joy1; // row lines, PB
        loop {
            let (old_cols, old_rows) = (cols, rows);
            for col in 0..8 {
                let pressed = !self.keys[col]; // rows with a key down in this column
                if cols & (1 << col) == 0 {
                    rows &= !pressed;
                }
                if pressed & !rows != 0 {
                    cols &= !(1 << col);
                }
            }
            if (cols, rows) == (old_cols, old_rows) {
                return (cols, rows);
            }
        }
    }

    fn io_read(&mut self, addr: u16) -> u8 {
        if matches!(addr, 0xd000..=0xd3ff) && matches!(addr & 0x3f, 0x1e | 0x1f) {
            self.collisions_on();
            self.collisions_to_now();
        }
        if matches!(addr, 0xd000..=0xd3ff) && matches!(addr & 0x3f, 0x19 | 0x1a) {
            self.collisions_to_now(); // their interrupt bits, drawn up to this cycle
        }
        if addr >= 0xde00
            && self.cart.is_some()
            && let Some(v) = self.cart_io(|c, open| c.io_read(addr, open))
        {
            return v;
        }
        match addr {
            0xdc00..=0xdcff => {
                self.sync_cias();
                // only the ports need the keyboard and joysticks
                let (a, b) = if addr & 0x0e == 0 { self.cia1_lines() } else { (0xff, 0xff) };
                let v = self.cia1.read(addr, a, b);
                self.irq_changed(self.clock + 1);
                return v;
            }
            0xdd00..=0xddff => {
                self.sync_cias();
                if addr & 0x0f == 0 {
                    let lines = match &mut self.drive {
                        Some(d) => d.iec_read(self.clock),
                        None => self.iec_fast_lines(),
                    };
                    return self.cia2_pa(lines);
                }
                return self.cia2.read(addr, 0xff, 0xff);
            }
            // nothing drives these bits: the CPU reads what the VIC fetched in the first
            // half of this cycle (VICE's `colorram_read`, and I/O 1/2 without a cartridge)
            0xd800..=0xdbff => return self.color[(addr & 0x3ff) as usize] | (self.phi1_byte() & 0xf0),
            0xdf00..=0xdfff if self.reu.is_some() => {
                let Some(r) = &mut self.reu else { return 0 };
                let v = r.read(addr);
                self.irq_changed(self.clock + 1);
                return v;
            }
            0xde00..=0xdfff => return self.phi1_byte(),
            _ => {}
        }
        let v = self.io_value(addr);
        if matches!(addr, 0xd000..=0xd3ff) {
            self.vic_accessed(v);
        }
        match addr {
            0xd000..=0xd3ff => match addr & 0x3f {
                // VICE clears the register in the next cycle, after that cycle's draw: its
                // collisions are lost as well
                0x1e => (self.coll_ss, self.ss_skip) = (0, self.line_cycle as usize + 2),
                0x1f => (self.coll_sb, self.sb_skip) = (0, self.line_cycle as usize + 2),
                _ => {}
            },
            0xd400..=0xd7ff => return self.sid.read(self.clock, addr as u8),
            _ => {}
        }
        v
    }

    /// A new compare value: VICE compares it from the cycle after the write (after a write
    /// in a line's last cycle, with the next line's number; line 0's first cycle still
    /// reads 311). A second write before then replaces it unseen.
    fn set_raster_cmp(&mut self, cmp: u16) {
        self.raster_cmp = cmp;
        self.raster_due = self.raster_due.min(self.clock + 1);
    }

    fn io_write(&mut self, addr: u16, v: u8) {
        if self.cart.is_some() && matches!(addr, 0xd100..=0xd1ff | 0xde00..=0xdfff) && self.cart_takes(addr, v) {
            self.not_stored(addr);
            return;
        }
        match addr {
            0xd000..=0xd3ff => {
                let r = (addr & 0x3f) as usize;
                self.vic_accessed(v);
                // sprite Y, $D011 (badline) and $D015 count for cycle 58 up to the cycle before
                if self.line_cycle >= C58_CYCLE && matches!(r, 0x01..=0x0f | 0x11 | 0x15) && r & 1 == 1 {
                    self.late_checks();
                }
                if matches!(r, 0..=0x11 | 0x15..=0x18 | 0x1b..=0x1d | 0x20..=0x2e) {
                    if matches!(r, 0x11 | 0x18) {
                        self.vic_catch_up();
                    }
                    self.vl.rec.write(self.line_cycle, r as u8, v);
                }
                match r {
                    0x11 => {
                        self.vl.d011_old = self.vic[0x11];
                        self.vl.d011_at = self.clock;
                        self.vic[0x11] = v;
                        if self.line == 0x30 && v & 0x10 != 0 {
                            self.den_latch = true;
                        }
                        self.badline_changed();
                        self.set_raster_cmp((self.raster_cmp & 0xff) | ((v as u16 & 0x80) << 1));
                    }
                    0x12 => self.set_raster_cmp((self.raster_cmp & 0x100) | v as u16),
                    0x19 => {
                        // VICE latches a collision in the cycle it is drawn: those up to
                        // now are in before the acknowledgement
                        self.collisions_to_now();
                        self.vic_latch &= !(v & 0x0f);
                        if v & 4 != 0 {
                            self.coll_ack_at[0] = self.clock;
                        }
                        if v & 2 != 0 {
                            self.coll_ack_at[1] = self.clock;
                        }
                        self.irq_changed(self.clock + 1);
                    }
                    0x1a => {
                        self.collisions_to_now();
                        if v & 0x06 != 0 {
                            self.collisions_on();
                        }
                        self.vic_enable = v & 0x0f;
                        self.irq_changed(self.clock + 1);
                    }
                    0x17 => {
                        self.expansion_cleared(!v & !self.vl.ff & self.vic[0x17]);
                        self.vic[0x17] = v;
                    }
                    0x13 | 0x14 | 0x1e | 0x1f => {} // light pen and collisions are read-only
                    _ => self.vic[r] = v,
                }
            }
            0xd400..=0xd7ff => {
                self.sid.write(self.clock, addr as u8, v);
                self.sid_writes += 1;
                if let Some(log) = &mut self.sid_log {
                    log.push(SidWrite {
                        clock: self.clock,
                        frame: self.frame,
                        line: self.line,
                        cycle: self.line_cycle as u8,
                        reg: (addr & 0x1f) as u8,
                        value: v,
                    });
                }
                if addr == 0xd7ff && self.debug_exit.is_none() {
                    self.debug_exit = Some(v);
                    self.debug_exit_at = self.clock;
                }
            }
            0xd800..=0xdbff => self.color[(addr & 0x3ff) as usize] = v & 0x0f,
            0xdc00..=0xdcff => {
                self.sync_cias();
                let ports = self.cia1.port_drive();
                self.cia1.write(addr, v);
                self.irq_changed(self.clock + 1);
                if addr & 0x0c == 0 && self.cia1.port_drive() != ports {
                    self.pen_line();
                }
            }
            0xdd00..=0xddff => {
                self.sync_cias();
                let old = self.vic_bank();
                if addr & 0x0d == 0 {
                    self.vic_catch_up(); // the VIC's bank
                }
                self.cia2.write(addr, v);
                let new = self.vic_bank();
                if new != old {
                    self.bank_switched(old >> 14, new >> 14, addr & 0x0f == 2);
                }
                if addr & 0x0d == 0 {
                    let pa = self.cia2.pra | !self.cia2.ddra;
                    if pa != self.iec_pa {
                        self.iec_pa = pa;
                        self.iec_fast = !pa;
                        if let Some(d) = &mut self.drive {
                            d.iec_write(pa, self.clock);
                        }
                    }
                }
            }
            0xdf00..=0xdfff => {
                if let Some(r) = &mut self.reu {
                    match r.write(addr, v) {
                        Start::No => {}
                        Start::Now => self.dma = DMA_NOW,
                        Start::AtFf00 => self.dma = self.dma & (DMA_NOW | DMA_BY_POKE) | DMA_AT_FF00,
                    }
                    self.irq_changed(self.clock + 1);
                }
            }
            _ => {}
        }
    }

    /// CIA2 port A as VICE's `read_ciapa` reads it: bits 0-5 as the CIA drives them, the
    /// serial bus `lines` (bits 6, 7) ORed over them whatever the direction register says.
    fn cia2_pa(&self, lines: u8) -> u8 {
        ((self.cia2.pra | !self.cia2.ddra) & 0x3f) | lines
    }

    /// The bus without a device (VICE's `iecbus_cpu_read_conf0`): a line is low exactly
    /// when the C64 itself pulls it, so CLK IN and DATA IN read CLK OUT and DATA OUT
    /// inverted.
    fn iec_fast_lines(&self) -> u8 {
        (self.iec_fast & 0x30) << 2
    }

    /// Start of the 16 KB the VIC sees (CIA2 port A bits 0-1, inverted).
    pub fn vic_bank(&self) -> u16 {
        if let Some(b) = self.bank_glitch {
            return b;
        }
        (3 - ((self.cia2.pra | !self.cia2.ddra) & 3) as u16) * 0x4000
    }

    /// The bank changed from `old` to `new` (0-3) in this cycle. The C64C's custom glue
    /// chip (VICE's default, `GlueLogic` 1) takes a cycle for some changes, in which the
    /// VIC's next fetches see another bank: bank 3 when both bits flip towards bank 1 or 2,
    /// the old bank when a DDR write lowers the bank (`c64_glue_set_vbank`).
    fn bank_switched(&mut self, old: u16, new: u16, ddr: bool) {
        let between = if old ^ new == 3 && (new == 1 || new == 2) {
            3
        } else if ddr && new < old && old ^ new != 3 {
            old
        } else {
            return;
        };
        self.bank_glitch = Some(between * 0x4000);
        self.gfx_to(self.line_cycle + 1);
        self.sprites_to(self.clock + 1);
        self.bank_glitch = None;
    }

    pub fn screen_base(&self) -> u16 {
        self.vic_bank() + ((self.vic[0x18] >> 4) as u16) * 0x400
    }

    /// What the VIC reads at a 14-bit address in its bank (char ROM at $1000/$9000).
    pub fn vic_read(&self, a: u16) -> u8 {
        self.vic_read_in(self.vic_bank(), a)
    }

    pub(crate) fn vic_read_in(&self, bank: u16, a: u16) -> u8 {
        self.vic_fetch(0, bank, a)
    }

    /// A VIC fetch in the first (0) or second (1) half of a cycle: a cartridge can be
    /// visible in one of them only.
    #[inline(always)]
    fn vic_fetch(&self, half: usize, bank: u16, a: u16) -> u8 {
        if let Some(c) = &self.cart
            && c.ultimax(half)
        {
            let under = self.ram[(bank + (a & 0x3fff)) as usize];
            return if a & 0x3000 == 0x3000 { c.peek_high(a as usize & 0xfff | 0x1000).unwrap_or(under) } else { under };
        }
        if (bank == 0 || bank == 0x8000) && (a & 0x3000) == 0x1000 {
            self.roms.chargen[(a & 0x0fff) as usize]
        } else {
            self.ram[(bank + (a & 0x3fff)) as usize]
        }
    }
}

impl Bus for C64Bus {
    #[inline(always)]
    fn read(&mut self, addr: u16) -> u8 {
        if self.exact {
            self.cpu_access(addr, false);
        }
        let v = match self.map[(addr >> 12) as usize] {
            Page::Ram if addr > 1 => self.ram[addr as usize],
            Page::Io => {
                if self.read_wait.is_some() {
                    self.waited_read(addr); // (not a transfer's read)
                }
                let v = self.io_read(addr);
                if let Some(l) = &mut self.write_log {
                    l.chip = Some((addr, v));
                }
                v
            }
            Page::Cart => self.cart_read(addr),
            _ => self.peek(addr),
        };
        if self.exact {
            self.advance(1);
        }
        v
    }

    #[inline(always)]
    fn write(&mut self, addr: u16, v: u8) {
        if self.exact {
            self.cpu_access(addr, true);
        }
        if self.write_log.is_some() {
            self.log_write(addr, v, false);
        }
        if self.dma == 0 || !self.write_before_dma(addr) {
            self.store(addr, v);
        } else {
            self.not_stored(addr);
        }
        if self.exact {
            self.advance(1);
        } else if self.dma & DMA_NOW != 0 {
            self.run_dma(addr);
        }
    }

    #[inline(always)]
    fn read_waited(&self) -> bool {
        self.cpu_cycles[2] != self.cpu_cycles[1] + 1
    }

    /// As VICE has it: $EF, and $EE when the operand's fetch had to wait.
    fn ane_constant(&self) -> u8 {
        if self.read_waited() { 0xee } else { 0xef }
    }

    /// The NMI line fell before the flags were pushed (the cycle just done).
    fn nmi_takes_over(&mut self) -> bool {
        self.sync_cias();
        if self.nmi_at < self.cpu_cycles[2] {
            self.nmi_at = u64::MAX;
            return true;
        }
        false
    }
}

impl C64Bus {
    /// Note the write that is about to happen, if its address is logged.
    #[cold]
    #[inline(never)]
    fn log_write(&mut self, addr: u16, new: u8, dma: bool) {
        if !self.write_log.as_ref().is_some_and(|l| l.on[(addr >> 6) as usize] >> (addr & 63) & 1 != 0) {
            return;
        }
        // (a transfer to $00 or $01 goes to the RAM there)
        let io = if addr < 2 { !dma } else { self.map[(addr >> 12) as usize] == Page::Io };
        let old = match addr {
            _ if dma && !io => self.ram[addr as usize],
            0 => self.port_ddr,
            1 => self.port,
            _ if !io => self.ram[addr as usize],
            0xd000..=0xd3ff => match addr & 0x3f {
                0x12 => self.raster_cmp as u8,
                0x19 | 0x1a | 0x1e | 0x1f | 0x2f.. => self.io_value(addr),
                r => self.vic[r as usize],
            },
            0xd400..=0xd7ff => self.sid.regs[(addr & 0x1f) as usize],
            _ => {
                self.sync_cias();
                self.io_value(addr)
            }
        };
        let (clock, frame, line, cycle) = (self.clock, self.frame, self.line, self.line_cycle as u8);
        if let Some(l) = &mut self.write_log {
            l.writes.push(Write { clock, frame, line, cycle, pc: l.pc, addr, old, new, io, dma, poked: dma && l.poked, stored: true });
        }
    }

    /// The write to `addr` in this cycle did not get there.
    #[cold]
    #[inline(never)]
    fn not_stored(&mut self, addr: u16) {
        let Some(l) = &mut self.write_log else { return };
        for v in [Some(&mut l.writes), l.outside.as_mut()] {
            if let Some(w) = v.and_then(|v| v.last_mut())
                && (w.addr, w.clock) == (addr, self.clock)
            {
                w.stored = false;
            }
        }
    }

    #[inline(always)]
    fn log_op(&mut self, op: u8) {
        if let Some(l) = &mut self.write_log {
            l.op = op;
        }
    }

    /// The bytes of what sits in the expansion port: a copy of the machine has them too.
    pub(crate) fn expansion_bytes(&self) -> usize {
        self.reu.as_ref().map_or(0, |r| r.bytes()) + self.cart.as_ref().map_or(0, |c| c.bytes())
    }

    #[inline(always)]
    fn log_pc(&mut self, pc: u16) {
        if let Some(l) = &mut self.write_log {
            l.pc = pc;
        }
    }

    /// A read an input script may be waiting for.
    #[cold]
    #[inline(never)]
    fn waited_read(&mut self, addr: u16) {
        let Some(w) = &mut self.read_wait else { return };
        let Some((_, left, _)) = w.open.front_mut().filter(|w| w.0 == addr) else { return };
        *left = left.saturating_sub(1);
        if *left == 0 {
            let (_, _, actions) = w.open.pop_front().unwrap();
            w.done.push_back((self.frame, self.clock));
            for a in actions {
                a.apply(self);
            }
        }
    }

    #[inline(always)]
    fn store(&mut self, addr: u16, v: u8) {
        match addr {
            // The RAM under the port gets what the VIC read in this cycle's first half.
            // An output bit 6 or 7 that becomes an input keeps its level as a charge; one
            // written as an output charges it. Each draws a leak time from the shared
            // generator, after the TOD ticks before it (VICE's order: $00 bit 6 then 7,
            // $01 bit 7 then 6).
            0 => {
                self.ram[0] = self.phi1_byte();
                let turned = self.port_ddr & !v & 0xc0;
                if turned != 0 {
                    self.sync_cias();
                    for (k, bit) in [(0, 0x40), (1, 0x80)] {
                        if turned & bit != 0 {
                            self.charge_port(k, self.port & bit);
                        }
                    }
                }
                self.port_ddr = v;
                self.port_written();
            }
            1 => {
                self.ram[1] = self.phi1_byte();
                if self.port_ddr & 0xc0 != 0 {
                    self.sync_cias();
                    for (k, bit) in [(1, 0x80), (0, 0x40)] {
                        if self.port_ddr & bit != 0 {
                            self.charge_port(k, v & bit);
                        }
                    }
                }
                self.port = v;
                self.port_written();
            }
            _ if self.map[(addr >> 12) as usize] == Page::Io => self.io_write(addr, v),
            _ => {
                if self.cart.is_some() && !self.cart_write(addr, v) {
                    self.not_stored(addr);
                    return;
                }
                if self.clock >= self.vl.due {
                    self.vic_catch_up();
                }
                self.ram[addr as usize] = v; // also under ROM
            }
        }
    }
}

/// The keyboard matrix by name: `KEY_NAMES[column][row]`, column = the CIA1 port A bit
/// that selects it, row = the port B bit that reads it (as in `C64Bus::keys`).
pub const KEY_NAMES: [[&str; 8]; 8] = [
    ["del", "return", "crsr_right", "f7", "f1", "f3", "f5", "crsr_down"],
    ["3", "w", "a", "4", "z", "s", "e", "lshift"],
    ["5", "r", "d", "6", "c", "f", "t", "x"],
    ["7", "y", "g", "8", "b", "h", "u", "v"],
    ["9", "i", "j", "0", "m", "k", "o", "n"],
    ["+", "p", "l", "-", ".", ":", "@", ","],
    ["pound", "*", ";", "home", "rshift", "=", "up_arrow", "/"],
    ["1", "left_arrow", "ctrl", "2", "space", "cbm", "q", "runstop"],
];

impl C64Bus {
    /// Hold down the named key (see `KEY_NAMES`); false if there is no such key.
    pub fn press(&mut self, name: &str) -> bool {
        for (col, rows) in KEY_NAMES.iter().enumerate() {
            if let Some(row) = rows.iter().position(|&k| k == name) {
                self.keys[col] &= !(1 << row);
                return true;
            }
        }
        false
    }

    /// Release every key.
    pub fn release_keys(&mut self) {
        self.keys = [0xff; 8];
    }
}

// ---------------------------------------------------------------- the machine

/// The CPU reached a watched address (`C64::watch`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub pc: u16,
    /// Cycles since power-on, as VICE's monitor counts them.
    pub clock: u64,
    /// Raster line and cycle (from 0) at which the instruction starts.
    pub line: u16,
    pub cycle: u8,
    /// The registers before the instruction.
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub p: u8,
}

/// The answer of one of VICE's autostart screen checks.
enum Check {
    Yes,
    No,
    NotYet,
}

/// A file name as typed on the C64 (ASCII letters become the unshifted PETSCII ones). As
/// VICE's autostart, the name ends at its first $A0 (a directory entry's padding), and an
/// empty one is `*`.
fn petscii_name(name: &[u8]) -> Vec<u8> {
    let name = &name[..name.iter().position(|&c| c == 0xa0).unwrap_or(name.len())];
    if name.is_empty() {
        return b"*".to_vec();
    }
    name.iter().map(|c| c.to_ascii_uppercase()).collect()
}

/// A whole C64, as c64run runs it (`C64::new`):
///
/// ```no_run
/// use r65::c64::{Roms, C64, CYCLES_PER_FRAME};
/// let mut m = C64::new(Roms::find()?);              // VICE's ROMs, or $R65_C64_ROMS
/// let prg = std::fs::read("game.prg")?;
/// m.autostart_like_vice(&prg)?;                      // LOAD and RUN when VICE would
/// m.run_until(m.bus.clock + 100 * CYCLES_PER_FRAME); // 100 frames
/// let labels = r65::profile::Labels::parse(&std::fs::read_to_string("labels.txt")?)?;
/// let main_loop = labels.addr("main_loop").ok_or("no main_loop")?;
/// m.run_until_pc(main_loop, m.bus.clock + 50 * CYCLES_PER_FRAME)?; // the next visit
/// m.bus.joy2 = !0x10;                                // fire held (bits low = pressed)
/// m.run_until(m.bus.clock + 10 * CYCLES_PER_FRAME);
/// println!("score byte: {}", m.bus.peek(0x0400));    // what the CPU sees there
/// print!("{}", m.screen_text());
/// m.save_png(std::path::Path::new("shot.png"))?;     // VICE's screenshot size and colours
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
pub struct C64 {
    pub cpu: Mpu,
    pub bus: C64Bus,
    /// Addresses to watch: every time an instruction starts at one of them, `hits` gets
    /// an entry (like `trace exec` in VICE's monitor).
    pub watch: Vec<u16>,
    pub hits: Vec<Hit>,
    /// How often each undocumented opcode was executed. With `cpu.real_chip` they do what
    /// the chip does; without it they are py65's 2-byte NOPs.
    pub undocumented: [u64; 256],
    pub instructions: u64,
    /// The clock at which the last `step` began an IRQ or NMI entry after its instruction,
    /// `u64::MAX` if it took none (a BRK is an instruction). For the profiler.
    pub entry_at: u64,
}

impl C64 {
    /// Power on the machine c64run runs: the CPU as the real chip (`cpu.real_chip`; false
    /// gives py65's core, c64run's `--py65`), the 8580 SID, the C64C's 8521 CIAs, badlines,
    /// collisions found when the program first looks. It starts at the KERNAL's reset
    /// vector; VICE's random numbers are seeded as `x64sc -seed 1` seeds them (`with_seed`).
    pub fn new(roms: Roms) -> Self {
        Self::with_seed(roms, 1)
    }

    /// Power on with VICE's random numbers seeded as `x64sc -seed SEED` seeds them.
    ///
    /// The bus keeps time with the chip's cycles (`bus.exact`) from the first `step` (or
    /// `reset_cpu`) on, which sets it from `cpu.real_chip`; before that, direct bus reads
    /// and writes (and a bare `cpu.reset(&mut m.bus)`) do not advance the machine, which is
    /// how tests and `autostart` set it up.
    pub fn with_seed(roms: Roms, seed: u64) -> Self {
        let mut bus = C64Bus::with_seed(roms, seed);
        let mut cpu = Mpu::with_start_pc(&mut bus, None);
        cpu.real_chip = true; // as c64run (`--py65` turns it off)
        cpu.p |= INTERRUPT; // the chip's reset sets I (VICE shows it at the first instruction)
        bus.tick(RESET_CYCLES);
        C64 { cpu, bus, watch: Vec::new(), hits: Vec::new(), undocumented: [0; 256], instructions: 0, entry_at: u64::MAX }
    }
    /// Switch the machine on with this in its expansion port (before it has run): the CPU
    /// begins at the reset vector it sees then.
    pub fn set_cart(&mut self, cart: Cart) {
        self.bus.set_cart(Some(cart));
        self.cpu.pc = u16::from_le_bytes([self.bus.peek(0xfffc), self.bus.peek(0xfffd)]);
    }


    /// The CPU's reset, through the machine: the bus first takes the CPU's mode (as `step`
    /// does), so in real-chip mode the seven cycles are the machine's too (a bare
    /// `cpu.reset(&mut m.bus)` before the first `step` advances only the CPU). RAM and the
    /// chips are left as they are: this is not the reset button (VICE's reset also starts
    /// the VIC's raster over and resets the CIAs, the SID and the drive).
    pub fn reset_cpu(&mut self) {
        self.bus.exact = self.cpu.real_chip;
        self.cpu.reset(&mut self.bus);
        self.bus.sync_cias();
    }

    /// One instruction, then interrupts are taken (NMI first).
    ///
    /// In real-chip mode the core puts every cycle on the bus, and each access is one
    /// cycle of device time (`C64Bus::cpu_access`). In py65 mode the instruction's cycles
    /// pass after it.
    #[inline]
    pub fn step(&mut self) {
        let before = self.cpu.processor_cycles;
        let jammed = self.cpu.jammed;
        self.entry_at = u64::MAX;
        if !self.watch.is_empty() && !jammed && self.watch.contains(&self.cpu.pc) {
            let (clock, line, cycle) = (self.bus.clock, self.bus.line, self.bus.line_cycle as u8);
            let c = &self.cpu;
            self.hits.push(Hit { pc: c.pc, clock, line, cycle, a: c.a, x: c.x, y: c.y, sp: c.sp, p: c.p });
        }
        let exact = self.cpu.real_chip;
        self.bus.exact = exact;
        self.bus.log_pc(self.cpu.pc);
        let i_before = self.cpu.p & INTERRUPT;
        let op = self.cpu.step(&mut self.bus);
        self.bus.log_op(op);
        self.bus.sync_cias();
        if jammed {
            if !exact {
                self.bus.tick(1);
            }
            return; // a stopped CPU takes no interrupts
        }
        self.instructions += 1;
        if tables::CYCLES[op as usize] == 0 {
            self.undocumented[op as usize] += 1;
            if !exact {
                // py65 charges nothing for these; keep time moving
                self.cpu.processor_cycles = self.cpu.processor_cycles.wrapping_add(2);
            }
        }
        if !exact {
            if let Some((c, at)) = self.bus.vl.late.take() {
                let v = self.bus.ram[self.cpu.pc as usize];
                self.bus.late_badline(c, at, v);
            }
            self.bus.tick(self.cpu.processor_cycles.wrapping_sub(before));
        }
        // The chip decides in an instruction's last cycle, from the IRQ line as it was one
        // cycle before (a stalled CPU keeps looking, so that is clock time, not CPU
        // cycles). A taken branch that stays in its page decides one CPU cycle earlier.
        // CLI, SEI and PLP change the I flag too late for their own decision.
        // An NMI is an edge: once the line has fallen it stays wanted until it is taken, at
        // the first decision after it, and it goes before an IRQ.
        if op == 0x00 {
            // BRK is the interrupt sequence itself: nothing is taken right after it (the
            // handler's first instruction runs first); an NMI can take it over (in exact
            // mode inside the sequence: `Bus::nmi_takes_over`)
            if !exact {
                self.nmi_takes_over();
            }
            return;
        }
        if self.cpu.jammed {
            return;
        }
        // VICE's `maincpu_steal_cycles`: when the VIC stalls the CPU in the last cycle of a
        // CLI, the CLI does not delay the interrupt; stalled cycles in a SEI do not count
        // towards an IRQ's delay (towards an NMI's they do).
        self.bus.collision_irq();
        let c = self.bus.cpu_cycles;
        let stalled = exact && c[2] - c[1] > 1;
        let i_flag = if matches!(op, 0x78 | 0x28) || (op == 0x58 && !stalled) {
            i_before
        } else {
            self.cpu.p & INTERRUPT
        };
        let nmi_decided = c[if op & 0x1f == 0x10 && self.cpu.excycles == 1 { 1 } else { 2 }];
        let decided = if op == 0x78 && stalled { c[1] + 1 } else { nmi_decided };
        let b = self.cpu.processor_cycles;
        self.bus.log_pc(self.cpu.pc);
        if self.bus.nmi_at < nmi_decided {
            self.bus.nmi_at = u64::MAX;
            self.entry_at = self.bus.clock;
            self.cpu.nmi(&mut self.bus);
        } else if i_flag == 0
            && (self.bus.irq_at < decided || (self.bus.irq_was.0 < decided && decided <= self.bus.irq_was.1))
        {
            self.entry_at = self.bus.clock;
            self.cpu.irq_now(&mut self.bus);
            if !exact {
                self.bus.tick(self.cpu.processor_cycles.wrapping_sub(b));
                self.nmi_takes_over();
            }
            return;
        } else {
            return;
        }
        if !exact {
            self.bus.tick(self.cpu.processor_cycles.wrapping_sub(b));
        }
    }

    /// py65 mode, after a BRK or the entry into an IRQ: if the NMI line fell before the
    /// flags were pushed (the fifth of the sequence's seven cycles), the chip has fetched
    /// the NMI vector instead of the IRQ vector. What it pushed stays (after a BRK: with B
    /// set). (Exact mode decides this inside the sequence: `Bus::nmi_takes_over`.)
    fn nmi_takes_over(&mut self) {
        if self.bus.nmi_at < self.bus.cpu_cycles[0] {
            self.bus.nmi_at = u64::MAX;
            self.cpu.pc = self.bus.peek(0xfffa) as u16 | (self.bus.peek(0xfffb) as u16) << 8;
        }
    }

    /// Run until `clock` (all cycles, stolen ones included) reaches `until`.
    /// (`clock` is a u64 of C64 cycles: it would take 590,000 years to overflow.)
    pub fn run_until(&mut self, until: u64) {
        while self.bus.clock < until {
            self.step();
        }
    }

    /// Run until an instruction is about to begin at `pc` (at once if the CPU is there
    /// already: `step` first to get its next visit), at most until the clock reaches
    /// `max`. Gives the clock it stopped at; an error if `max` came first or the CPU
    /// jammed.
    pub fn run_until_pc(&mut self, pc: u16, max: u64) -> Result<u64, String> {
        while self.cpu.pc != pc || self.cpu.jammed {
            if self.cpu.jammed {
                return Err(format!("the CPU jammed at ${:04x} (clock {})", self.cpu.pc.wrapping_sub(1), self.bus.clock));
            }
            if self.bus.clock >= max {
                return Err(format!("${pc:04x} not reached by clock {max} (the CPU is at ${:04x})", self.cpu.pc));
            }
            self.step();
        }
        // an instruction that began before `max` can end after it
        if self.bus.clock > max {
            return Err(format!("${pc:04x} reached at clock {}, after {max}", self.bus.clock));
        }
        Ok(self.bus.clock)
    }

    /// Run `cycles` more cycles (to the end of the instruction in which they are over).
    pub fn run_for(&mut self, cycles: u64) {
        self.run_until(self.bus.clock.saturating_add(cycles));
    }

    /// Run to the next time an instruction begins at `pc`, at least one instruction from
    /// here: if the CPU is there already, to the visit after this one. Gives the clock; an
    /// error if that takes more than `within` cycles or the CPU jams.
    ///
    /// This is how to run a program frame by frame *in its own time*. `run_frames` stops
    /// where the raster begins a frame, in the middle of whatever the program is doing: a
    /// score can be half counted there. Stop instead at code the program runs once per
    /// frame, such as the top of its main loop, where everything of the last frame is done
    /// and nothing of the next has begun:
    ///
    /// ```no_run
    /// # use r65::c64::{C64, Roms, CYCLES_PER_FRAME};
    /// # let (mut m, main_loop) = (C64::new(Roms::find()?), 0x0810);
    /// for _ in 0..100 {
    ///     m.run_to_next(main_loop, 3 * CYCLES_PER_FRAME)?; // room for a slow frame
    ///     println!("lives: {}", m.bus.peek(0x0400));
    /// }
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// Choose an address reached exactly once per frame: not the loop that waits for the
    /// raster (reached again and again), and not one an interrupt handler shares.
    pub fn run_to_next(&mut self, pc: u16, within: u64) -> Result<u64, String> {
        let max = self.bus.clock.saturating_add(within);
        if !self.cpu.jammed {
            self.step();
        }
        self.run_until_pc(pc, max)
    }

    /// Log every write of the CPU to the `len` addresses from `addr` on, RAM and chips
    /// alike (more calls add more addresses): [`take_writes`](Self::take_writes) hands the
    /// list out. Not logged: writes a tool makes itself (`m.bus.ram[…] = …`). A
    /// read-modify-write instruction (`INC`) writes twice on the real chip, the old value
    /// first, and is logged twice.
    pub fn log_writes(&mut self, addr: u16, len: u32) {
        let l = self.bus.write_log.get_or_insert_with(|| Box::new(WriteLog { on: [0; 1024], pc: 0, op: 0, chip: None, poked: false, writes: Vec::new(), outside: None }));
        for a in (addr as u32..0x10000).take(len as usize) {
            l.on[(a >> 6) as usize] |= 1 << (a & 63);
        }
    }

    /// The logged writes since the last call, in order. Logging goes on.
    pub fn take_writes(&mut self) -> Vec<Write> {
        self.bus.write_log.as_mut().map(|l| std::mem::take(&mut l.writes)).unwrap_or_default()
    }

    /// `log_writes` of everything, and the writes no instruction made as well (`take_outside`).
    pub(crate) fn log_all_writes(&mut self) {
        self.log_writes(0, 0x10000);
        if let Some(l) = &mut self.bus.write_log {
            l.outside = Some(Vec::new());
        }
    }

    pub(crate) fn take_outside(&mut self) -> Vec<Write> {
        self.bus.write_log.as_mut().and_then(|l| l.outside.as_mut()).map(std::mem::take).unwrap_or_default()
    }

    /// While writes are logged: the opcode that ran last; the last read of a chip since
    /// this was asked, address and value; the writes not taken yet, and how many of the
    /// others.
    pub(crate) fn ran(&mut self) -> (u8, Option<(u16, u8)>) {
        self.bus.write_log.as_mut().map_or((0, None), |l| (l.op, l.chip.take()))
    }

    pub(crate) fn logged(&self) -> (&[Write], usize) {
        self.bus.write_log.as_ref().map_or((&[], 0), |l| (&l.writes, l.outside.as_ref().map_or(0, Vec::len)))
    }

    /// Log no more writes, and forget the ones not taken.
    pub fn stop_log(&mut self) {
        self.bus.write_log = None;
    }

    /// Run `n` frames.
    pub fn run_frames(&mut self, n: u64) {
        let target = self.bus.frame.saturating_add(n);
        while self.bus.frame < target {
            self.step();
        }
    }

    /// Boot to BASIC's READY prompt (the KERNAL waits for a key at $E5CD).
    pub fn boot(&mut self) -> Result<(), String> {
        let limit = self.bus.clock + 10_000_000;
        while self.bus.clock < limit {
            self.step();
            if self.cpu.pc == 0xe5cd && self.bus.clock > 1_000_000 {
                return Ok(());
            }
        }
        Err(format!("no READY after 10M cycles (pc={:04x})", self.cpu.pc))
    }

    /// Put a PRG into RAM like LOAD"…",8,1 and set BASIC's program pointers.
    /// Returns (load address, end address exclusive).
    pub fn load_prg(&mut self, prg: &[u8]) -> Result<(u16, u32), String> {
        if prg.len() < 3 {
            return Err(format!("PRG too short ({} bytes)", prg.len()));
        }
        let load = u16::from_le_bytes([prg[0], prg[1]]);
        let data = &prg[2..];
        if data.len() > 0x10000 - load as usize {
            return Err(format!("PRG at ${load:04x} with {} bytes runs past $FFFF", data.len()));
        }
        let end = load as usize + data.len();
        // BASIC's start pointer as it was before the load (the data may cover $2B/$2C)
        let start = [self.bus.ram[0x2b], self.bus.ram[0x2c]];
        self.bus.ram[load as usize..end].copy_from_slice(data);
        for zp in [0x2d, 0x2f, 0x31, 0xae] {
            self.bus.ram[zp] = end as u8;
            self.bus.ram[zp + 1] = (end >> 8) as u8;
        }
        self.bus.ram[0x2b..0x2d].copy_from_slice(&start);
        self.bus.ram[0xac..0xae].copy_from_slice(&start);
        Ok((load, end as u32))
    }

    /// Connect a 1541 with the DOS ROM `rom` as unit 8, with `disk` in it (or empty). Call
    /// it right after `C64::new`: the drive powers on with the C64.
    pub fn attach_drive(&mut self, rom: &[u8], disk: Option<crate::gcr::GcrDisk>) -> Result<(), String> {
        // VICE resets the drive when the C64's reset sequence is done (maincpu_clk = 6):
        // that phase between the two clocks decides on which C64 cycle each drive
        // instruction falls (checked against x64sc over a whole LOAD)
        let mut d = Drive1541::new(rom, self.bus.clock)?;
        d.set_c64_clock(self.bus.video.clock_hz());
        if let Some(g) = disk {
            d.insert(g);
        }
        self.bus.drive = Some(Box::new(d));
        Ok(())
    }

    /// Type PETSCII text of any length: as much as fits into the keyboard buffer, the rest
    /// once the KERNAL has taken it, running the machine meanwhile.
    pub fn type_text(&mut self, bytes: &[u8]) -> Result<(), String> {
        let limit = self.bus.clock + 10_000_000;
        for chunk in bytes.chunks(10) {
            while self.bus.ram[0xc6] != 0 {
                if self.bus.clock > limit {
                    return Err("the KERNAL does not take keys".into());
                }
                self.step();
            }
            self.type_petscii(chunk);
        }
        Ok(())
    }

    /// Boot, LOAD"*",8,1 from the drive, RUN once BASIC is READY again
    /// (`autostart_disk_file`, within 120 s). Returns where the file went (start, end
    /// exclusive), as the KERNAL's LOAD put it.
    pub fn autostart_disk(&mut self) -> Result<(u16, u32), String> {
        let deadline = self.bus.clock + 120 * 985_248;
        self.autostart_disk_file(None, deadline)
    }

    /// `autostart_disk_like_vice`, from the moment BASIC is first READY (`boot`) instead
    /// of 3 s after power-on.
    pub fn autostart_disk_file(&mut self, file: Option<&[u8]>, deadline: u64) -> Result<(u16, u32), String> {
        self.boot()?;
        self.autostart_disk_stages(file, deadline)
    }

    /// Boot and start a disk as VICE 3.10's `x64sc -autostart DISK.d64` does (with
    /// `+autostart-delay-random`, as `autostart_like_vice`): from 3 s after power-on, at the
    /// first instruction where READY. stands above the cursor (in its first column, the
    /// cursor blink on), `LOAD"NAME",8,1` is typed (`NAME` = `*` without `file`; 10 keys at
    /// once, the rest at the next frame starts); then SEARCHING FOR and LOADING have to
    /// appear and, at the first instruction where READY. is back, RUN is typed. A program
    /// that starts itself (the CPU leaves the ROMs for RAM after LOADING) gets no RUN. The
    /// checks are VICE's (`autostart.c`), made after every instruction as VICE does; Err
    /// if one fails or the LOAD has not finished by clock `deadline`. Returns where the
    /// file went: its load address (in $AE/$AF when LOADING appears) and the end as the
    /// KERNAL leaves it in $AE/$AF (exclusive: $10000 for a file that ends at $FFFF).
    pub fn autostart_disk_like_vice(&mut self, file: Option<&[u8]>, deadline: u64) -> Result<(u16, u32), String> {
        while self.bus.clock < self.autostart_delay() {
            self.step();
        }
        self.autostart_disk_stages(file, deadline)
    }

    fn autostart_disk_stages(&mut self, file: Option<&[u8]>, deadline: u64) -> Result<(u16, u32), String> {
        let name = file.map_or(b"*".to_vec(), petscii_name);
        let mut load = b"LOAD\"".to_vec();
        load.extend_from_slice(&name);
        load.extend_from_slice(b"\",8,1\r");
        let stages: [(&[u8], bool); 4] =
            [(b"READY.", true), (b"SEARCHING FOR", false), (b"LOADING", false), (b"READY.", true)];
        let mut entered_rom = false;
        let mut start = None;
        for (n, &(text, ready)) in stages.iter().enumerate() {
            loop {
                match self.vice_autostart_check(text, ready) {
                    Check::Yes => break,
                    Check::No => {
                        let what = String::from_utf8_lossy(text).to_lowercase();
                        let screen = self.screen_text();
                        let msg = screen.lines().filter(|l| l.starts_with('?')).collect::<Vec<_>>().join(" ");
                        return Err(if msg.is_empty() { format!("no \"{what}\" where VICE's autostart looks") } else { msg });
                    }
                    Check::NotYet => {}
                }
                if self.left_rom(&mut entered_rom) {
                    if n == 0 {
                        return Err(format!("the CPU left the ROMs for ${:04x} before LOAD was typed", self.cpu.pc));
                    }
                    // the program started itself: VICE's autostart ends here, without RUN
                    return Ok(self.loaded(start));
                }
                if self.bus.clock > deadline {
                    return Err(format!("LOAD did not finish by cycle {deadline}"));
                }
                self.step();
            }
            match n {
                0 => self.bus.queue_keys(&load),
                2 => {
                    // the KERNAL has read the file's load address and not stored a byte yet
                    start = Some(u16::from_le_bytes([self.bus.ram[0xae], self.bus.ram[0xaf]]));
                    entered_rom = false;
                }
                _ => {}
            }
        }
        let r = self.loaded(start);
        self.type_petscii(b"RUN\r");
        Ok(r)
    }

    /// Where a LOAD put its file: `start` (BASIC's start if unknown), up to the end the
    /// KERNAL leaves in $AE/$AF (exclusive; it wraps to $0000 for a file that ends at $FFFF).
    fn loaded(&self, start: Option<u16>) -> (u16, u32) {
        let start = start.unwrap_or(u16::from_le_bytes([self.bus.ram[0x2b], self.bus.ram[0x2c]]));
        let end = u16::from_le_bytes([self.bus.ram[0xae], self.bus.ram[0xaf]]) as u32;
        (start, if end < start as u32 { end + 0x10000 } else { end })
    }

    /// VICE's `check_rom_area`, asked while an autostart waits: once the CPU has been in
    /// the KERNAL ($E000 on), has it gone on to RAM (not the BASIC ROM, not CHRGET at
    /// $73-$8A)? Then the program has started itself.
    fn left_rom(&self, entered: &mut bool) -> bool {
        let pc = self.cpu.pc;
        if !*entered {
            *entered = pc >= 0xe000;
            return false;
        }
        pc < 0xe000 && !(0xa000..0xc000).contains(&pc) && !(0x73..=0x8a).contains(&pc)
    }

    /// VICE's `check2`: is `text` on the cursor's line (`ready`: on the line above it, with
    /// the cursor in its first column and its blink on)? Not yet while keys wait or while
    /// the line holds only spaces and cursor-control codes where the text would be.
    fn vice_autostart_check(&self, text: &[u8], ready: bool) -> Check {
        let ram = &self.bus.ram;
        if ram[0xc6] != 0 || !self.bus.key_queue.is_empty() {
            return Check::NotYet;
        }
        let base = (ram[0xd1] as u16 | (ram[0xd2] as u16) << 8) & !0x3ff;
        let mut line = base.wrapping_add(ram[0xd6] as u16 * 40);
        let mut col = ram[0xd3];
        while col >= 40 {
            col -= 40;
            line = line.wrapping_add(40);
        }
        if ready && (col != 0 || ram[0xcc] != 0) {
            return Check::NotYet;
        }
        let at = if ready { line.wrapping_sub(40) } else { line };
        for (i, &c) in text.iter().enumerate() {
            let b = ram[at.wrapping_add(i as u16) as usize];
            if b != c % 64 {
                return if matches!(b, 0x20 | 0x0c | 0x13) { Check::NotYet } else { Check::No };
            }
        }
        Check::Yes
    }

    /// Put PETSCII bytes into the keyboard buffer (at most 10; 13 = RETURN).
    pub fn type_petscii(&mut self, bytes: &[u8]) {
        let n = bytes.len().min(10);
        self.bus.ram[0x277..0x277 + n].copy_from_slice(&bytes[..n]);
        self.bus.ram[0xc6] = n as u8;
    }

    /// Boot, load, RUN, as soon as BASIC is READY.
    pub fn autostart(&mut self, prg: &[u8]) -> Result<(u16, u32), String> {
        self.autostart_at(prg, 0, 0)
    }

    /// Boot, load, RUN at the moment VICE 3.10's `-autostartprgmode 1` does with its random
    /// delay switched off (`+autostart-delay-random`): 3 s after power-on. Measured with
    /// VICE's monitor: from power-on to the program's first instruction r65 and VICE then
    /// agree to the cycle.
    pub fn autostart_like_vice(&mut self, prg: &[u8]) -> Result<(u16, u32), String> {
        self.autostart_at_cycle(prg, self.autostart_delay())
    }

    /// `VICE_AUTOSTART_DELAY` for this machine: 3 s.
    pub fn autostart_delay(&self) -> u64 {
        3 * self.bus.video.clock_hz()
    }

    /// Boot, then load and RUN as VICE does when its delay ends at `cycle`: the keys are in
    /// the buffer one instruction after the first instruction that starts at or after
    /// `cycle` (measured against VICE for 14 delays, also where `cycle` falls into a
    /// badline), once READY. stands above the cursor as VICE checks it (Err if something
    /// else is there; no RUN if the CPU leaves the ROMs for RAM first).
    pub fn autostart_at_cycle(&mut self, prg: &[u8], cycle: u64) -> Result<(u16, u32), String> {
        self.boot()?;
        while self.bus.clock < cycle {
            self.step();
        }
        self.step();
        let r = self.load_prg(prg)?;
        // VICE then waits for READY. above the cursor (as for a disk) before it types RUN
        let (mut entered_rom, limit) = (false, self.bus.clock + 10_000_000);
        loop {
            match self.vice_autostart_check(b"READY.", true) {
                Check::Yes => break,
                Check::No => return Err("no READY. above the cursor after the program was put in (VICE types no RUN)".into()),
                Check::NotYet if self.left_rom(&mut entered_rom) => return Ok(r),
                Check::NotYet if self.bus.clock > limit => return Err("no READY. after the program was put in".into()),
                Check::NotYet => self.step(),
            }
        }
        self.type_petscii(b"RUN\r");
        Ok(r)
    }

    /// Boot, run on to raster line `line` of frame `frame` (if not there yet), then load and RUN.
    pub fn autostart_at(&mut self, prg: &[u8], frame: u64, line: u16) -> Result<(u16, u32), String> {
        self.boot()?;
        while self.bus.frame < frame || (self.bus.frame == frame && self.bus.line < line) {
            self.step();
        }
        let r = self.load_prg(prg)?;
        self.type_petscii(b"RUN\r");
        Ok(r)
    }

    /// The text screen as the VIC sees it: 25 lines of 40 characters, screen codes mapped
    /// to ASCII as in the lower-case character set (codes 1-26 are `a`-`z`, 65-90 `A`-`Z`)
    /// whatever set the VIC shows; anything else as '.'. Milestones and the checks in
    /// here match against it. [`screen_text_shown`](Self::screen_text_shown) reads the
    /// screen in the set the VIC shows.
    pub fn screen_text(&self) -> String {
        self.text_in(false)
    }

    /// The text screen as it looks: in the upper-case/graphics set of the character ROM
    /// (the KERNAL's at power-on) codes 1-26 are `A`-`Z` and 64-127 graphics ('.'); in the
    /// ROM's lower-case set as [`screen_text`](Self::screen_text). The set is the one the
    /// VIC reads ($D018 and its bank, $DD00); a set in RAM counts as the upper-case one
    /// when most of its letters (codes 1-26) are that set's, else as the lower-case one.
    pub fn screen_text_shown(&self) -> String {
        let base = ((self.bus.vic[0x18] & 0x0e) as u16) << 10;
        let same = (1..=26u16)
            .filter(|&c| (0..8).all(|r| self.bus.vic_read(base + c * 8 + r) == self.bus.roms.chargen[(c * 8 + r) as usize]))
            .count();
        self.text_in(same > 13)
    }

    /// Is `text` on the screen, in either reading ([`screen_text`](Self::screen_text),
    /// [`screen_text_shown`](Self::screen_text_shown)), within one line? The text as it
    /// stands, on the screen the registers point at now; [`screen`](Self::screen) also
    /// has the rows of a split screen, and patterns.
    pub fn screen_has(&self, text: &str) -> bool {
        self.screen_text().contains(text) || self.screen_text_shown().contains(text)
    }

    fn text_in(&self, upper: bool) -> String {
        let screen = ((self.bus.vic[0x18] >> 4) as u16) * 0x400;
        let ecm = self.bus.vic[0x11] & 0x40 != 0;
        let mut s = String::with_capacity(41 * 25);
        for cell in 0..1000u16 {
            s.push(crate::screen::read(self.bus.vic_read(screen + cell), ecm, upper));
            if cell % 40 == 39 {
                s.push('\n');
            }
        }
        s
    }

    /// Draw the current frame and save it as PNG (384×272, NTSC 384×247, as VICE's screenshots).
    /// Never changes machine state.
    pub fn save_png(&mut self, path: &Path) -> std::io::Result<()> {
        std::fs::write(path, self.png())
    }

    /// What `save_png` writes.
    pub fn png(&mut self) -> Vec<u8> {
        self.bus.draw();
        let mut rgb = Vec::with_capacity(self.bus.picture.len() * 3);
        for &c in &self.bus.picture {
            let p = PALETTE[(c & 15) as usize];
            rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
        png::encode(PIC_W as u32, self.bus.video.picture_height() as u32, &rgb)
    }
}

// ---------------------------------------------------------------- picture

pub const PIC_W: usize = 384;
pub const PIC_H: usize = 272;
/// First display column in the picture (sprite X 24 = picture X 32).
pub const LEFT: i32 = 32;
/// First display line in the picture: raster line 51 (picture Y = raster line - 16).
pub const TOP: i32 = 35;
pub const FIRST_LINE: i32 = 16;

/// The colours VICE's x64sc writes into `-exitscreenshot` PNGs with default settings
/// (its internal VIC-II colour generator, not a .vpl file), measured from a 16-bar test
/// picture with VICE 3.10 (Homebrew), 2026-12-17. Matching them lets pictures be
/// compared pixel by pixel.
pub const PALETTE: [u32; 16] = [
    0x000000, 0xffffff, 0xaf3c58, 0x7ef3d6, 0xaa40f5, 0x62d532, 0x2c3dec, 0xffff46, 0xb7631e, 0x775300, 0xee7b95,
    0x626262, 0x949494, 0xb7ff86, 0x7385ff, 0xcdcdcd,
];

impl C64Bus {
    /// Draw the screen as it is now into `picture`, line by line from what each line
    /// recorded (`crate::vicdraw`, VICE's draw pipeline cycle by cycle): lines the beam has
    /// finished in this frame, the rest from the frame before, as a monitor (and VICE's
    /// screenshot) shows it. Returns the collision masks of those lines; changes no state
    /// the CPU sees.
    pub fn draw(&mut self) -> (u8, u8) {
        let mut pic = std::mem::take(&mut self.picture);
        let height = self.video.picture_height();
        let (lines, first) = (self.video.lines_per_frame() as usize, self.video.first_line() as usize);
        pic.resize(PIC_W * height, 0);
        let (mut ss, mut sb) = (0, 0);
        let now = self.line as usize;
        let rec_of = |r: usize| if r < now { &self.vl.cur[r] } else { &self.vl.last[r] };
        // the line before line 0 loads its sprites 0-2 too; with the beam in line 0 that is the
        // end of the frame before the last, which `cur` still holds there
        let before = if now > 0 { &self.vl.last[lines - 1] } else { &self.vl.cur[lines - 1] };
        let mut d = Draw::new(before, self.old_vic, self.video);
        d.line(lines as u16 - 1, before, None);
        for r in 0..lines {
            let rec = rec_of(r);
            if r == now && r > 0 {
                // the frame before from here on: run its line before this one, which loads
                // sprites 0-2 and the graphics pipe, without drawing it
                let prev = &self.vl.last[r - 1];
                d.restart(prev);
                d.line(r as u16 - 1, prev, None);
            }
            let y = if r >= first { r } else { r + lines } - first;
            let out = if y < height { Some(&mut pic[y * PIC_W..(y + 1) * PIC_W]) } else { None };
            d.line(r as u16, rec, out);
            ss |= d.ss;
            sb |= d.sb;
        }
        self.picture = pic;
        (ss, sb)
    }

    /// What the pixel `x`, `y` of the picture is made of that `draw` would draw now.
    pub(crate) fn pixel(&self, x: usize, y: usize) -> Option<Pixel> {
        if x >= PIC_W || y >= self.video.picture_height() {
            return None;
        }
        let lines = self.video.lines_per_frame() as usize;
        let want = (y + self.video.first_line() as usize) % lines;
        let now = self.line as usize;
        let rec_of = |r: usize| if r < now { &self.vl.cur[r] } else { &self.vl.last[r] };
        let mut probe = crate::vicdraw::Probe::new(x, self.video);
        // as `draw`, but the line before the wanted one is watched as well
        let before = if now > 0 { &self.vl.last[lines - 1] } else { &self.vl.cur[lines - 1] };
        let mut d = Draw::new(before, self.old_vic, self.video);
        if want == 0 {
            d.line_watched(lines as u16 - 1, before, None, &mut probe);
        } else {
            d.line(lines as u16 - 1, before, None);
        }
        for r in 0..want {
            let last = r + 1 == want;
            if r == now && r > 0 {
                let prev = &self.vl.last[r - 1];
                d.restart(prev);
                d.line(r as u16 - 1, prev, None);
            }
            if last && want == now {
                break; // the line before comes from the frame before too
            }
            if last {
                d.line_watched(r as u16, rec_of(r), None, &mut probe);
            } else {
                d.line(r as u16, rec_of(r), None);
            }
        }
        if want == now && want > 0 {
            let prev = &self.vl.last[want - 1];
            d.restart(prev);
            d.line_watched(want as u16 - 1, prev, None, &mut probe);
        }
        probe.next_line();
        let mut row = [0; PIC_W];
        d.line_watched(want as u16, rec_of(want), Some(&mut row), &mut probe);
        let (now, len) = (now as u64, self.video.cycles_per_line());
        let back = if (want as u64) < now { now - want as u64 } else { now + lines as u64 - want as u64 };
        let start = (self.clock - self.line_cycle).saturating_sub(back * len);
        Some(Pixel { line: want as u16, start, color: row[x], seen: probe.found? })
    }
}

// ---------------------------------------------------------------- tiny PNG writer

mod png {
    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xffff_ffffu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }

    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }

    /// Bits into bytes, the first bit into the lowest place (deflate's order).
    struct Bits {
        out: Vec<u8>,
        acc: u32,
        n: u32,
    }

    impl Bits {
        fn put(&mut self, v: u32, len: u32) {
            self.acc |= v << self.n;
            self.n += len;
            while self.n >= 8 {
                self.out.push(self.acc as u8);
                self.acc >>= 8;
                self.n -= 8;
            }
        }

        /// A Huffman code: its first bit is the code's highest.
        fn code(&mut self, code: u32, len: u32) {
            self.put(code.reverse_bits() >> (32 - len), len);
        }

        /// A literal byte or length symbol (0-285) in deflate's fixed code.
        fn sym(&mut self, s: u32) {
            match s {
                0..=143 => self.code(0x30 + s, 8),
                144..=255 => self.code(0x190 + s - 144, 9),
                256..=279 => self.code(s - 256, 7),
                _ => self.code(0xc0 + s - 280, 8),
            }
        }
    }

    pub(super) const LEN_BASE: [u16; 29] =
        [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
    pub(super) const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
    pub(super) const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
        8193, 12289, 16385, 24577,
    ];
    pub(super) const DIST_EXTRA: [u8; 30] =
        [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

    /// One deflate block in the fixed code, with LZ77 matches found through hash chains
    /// (greedy, 32 tries). A C64 picture of 313 KB comes out at a few KB.
    pub(super) fn deflate(data: &[u8]) -> Vec<u8> {
        const WINDOW: usize = 32768;
        const HASH: usize = 1 << 15;
        let hash = |i: usize| ((data[i] as usize) << 10 ^ (data[i + 1] as usize) << 5 ^ data[i + 2] as usize) & (HASH - 1);
        let mut head = vec![usize::MAX; HASH];
        let mut prev = vec![usize::MAX; WINDOW];
        let mut bits = Bits { out: Vec::new(), acc: 0, n: 0 };
        bits.put(1, 1); // the last block
        bits.put(1, 2); // fixed Huffman codes
        let mut i = 0;
        let insert = |i: usize, head: &mut Vec<usize>, prev: &mut Vec<usize>| {
            if i + 2 < data.len() {
                let h = hash(i);
                prev[i % WINDOW] = head[h];
                head[h] = i;
            }
        };
        while i < data.len() {
            let (mut best, mut dist) = (0, 0);
            if i + 2 < data.len() {
                let mut cand = head[hash(i)];
                let max = (data.len() - i).min(258);
                for _ in 0..32 {
                    if cand == usize::MAX || i - cand > WINDOW - 1 {
                        break;
                    }
                    let l = (0..max).take_while(|&k| data[cand + k] == data[i + k]).count();
                    if l > best {
                        (best, dist) = (l, i - cand);
                        if l == max {
                            break;
                        }
                    }
                    let next = prev[cand % WINDOW];
                    if next == usize::MAX || next >= cand {
                        break;
                    }
                    cand = next;
                }
            }
            if best >= 3 {
                let c = LEN_BASE.iter().rposition(|&b| b as usize <= best).unwrap();
                bits.sym(257 + c as u32);
                bits.put((best - LEN_BASE[c] as usize) as u32, LEN_EXTRA[c] as u32);
                let d = DIST_BASE.iter().rposition(|&b| b as usize <= dist).unwrap();
                bits.code(d as u32, 5);
                bits.put((dist - DIST_BASE[d] as usize) as u32, DIST_EXTRA[d] as u32);
                for k in i..i + best {
                    insert(k, &mut head, &mut prev);
                }
                i += best;
            } else {
                bits.sym(data[i] as u32);
                insert(i, &mut head, &mut prev);
                i += 1;
            }
        }
        bits.sym(256);
        if bits.n > 0 {
            bits.out.push(bits.acc as u8);
        }
        bits.out
    }

    pub fn encode(w: u32, h: u32, rgb: &[u8]) -> Vec<u8> {
        let mut raw = Vec::with_capacity((w as usize * 3 + 1) * h as usize);
        for row in rgb.chunks(w as usize * 3) {
            raw.push(0);
            raw.extend_from_slice(row);
        }
        let mut z = vec![0x78, 0x01];
        z.extend_from_slice(&deflate(&raw));
        let (mut a, mut b) = (1u32, 0u32);
        for &x in &raw {
            a = (a + x as u32) % 65521;
            b = (b + a) % 65521;
        }
        z.extend_from_slice(&((b << 16) | a).to_be_bytes());

        let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine without ROMs whose RAM starts as zeros (the tests write what they need).
    fn bus() -> C64Bus {
        let mut b = C64Bus::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        b.ram.fill(0);
        b
    }

    /// Inflate one deflate block in the fixed code (all `png::deflate` writes).
    fn inflate_fixed(z: &[u8]) -> Vec<u8> {
        let mut pos = 0usize;
        let mut bit = |n: u32| -> u32 {
            let mut v = 0;
            for k in 0..n {
                v |= ((z[pos / 8] >> (pos % 8)) as u32 & 1) << k;
                pos += 1;
            }
            v
        };
        assert_eq!((bit(1), bit(2)), (1, 1), "one last block, fixed codes");
        let mut out: Vec<u8> = Vec::new();
        loop {
            // the code's bits come highest first
            let mut code = 0;
            let mut len = 0;
            let sym = loop {
                code = code << 1 | bit(1);
                len += 1;
                match (len, code) {
                    (7, 0..=0x17) => break code + 256,
                    (8, 0x30..=0xbf) => break code - 0x30,
                    (8, 0xc0..=0xc7) => break code - 0xc0 + 280,
                    (9, 0x190..=0x1ff) => break code - 0x190 + 144,
                    (9, _) => panic!("bad code"),
                    _ => {}
                }
            };
            match sym {
                0..=255 => out.push(sym as u8),
                256 => return out,
                _ => {
                    let c = (sym - 257) as usize;
                    let l = png::LEN_BASE[c] as usize + bit(png::LEN_EXTRA[c] as u32) as usize;
                    let d = (0..5).fold(0, |v, _| v << 1 | bit(1)) as usize;
                    let dist = png::DIST_BASE[d] as usize + bit(png::DIST_EXTRA[d] as u32) as usize;
                    for _ in 0..l {
                        out.push(out[out.len() - dist]);
                    }
                }
            }
        }
    }

    #[test]
    fn pictures_are_compressed_and_come_back_the_same() {
        let mut data: Vec<u8> = Vec::new();
        let mut r = 12345u32;
        for k in 0..200_000u32 {
            r = r.wrapping_mul(1_103_515_245).wrapping_add(12345);
            // runs, repeats far back (rows), and noise
            data.push(match k % 1153 {
                0..=400 => (k / 1153) as u8,
                401..=800 => (r >> 16) as u8 & 3,
                _ => (r >> 24) as u8,
            });
        }
        for d in [&b""[..], b"a", b"abcabcabcabcabcabc", &data] {
            let z = png::deflate(d);
            assert_eq!(inflate_fixed(&z), d);
        }
        assert!(png::deflate(&vec![7; 313_616]).len() < 2000);
    }

    /// A CPU reset through the machine right after power-on costs the machine the same
    /// seven cycles as the CPU (a bare `cpu.reset` there would leave the bus behind), and
    /// the two clocks stay together after it.
    #[test]
    fn a_cpu_reset_through_the_machine_keeps_both_clocks_together() {
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        let (clock, cycles) = (m.bus.clock, m.cpu.processor_cycles);
        m.reset_cpu();
        assert_eq!((m.bus.clock - clock, m.cpu.processor_cycles - cycles), (7, 7));
        assert_eq!(m.cpu.pc, 0); // the zeroed KERNAL's vector
        m.step(); // BRK ($00 reads the port's direction register, 0)
        assert_eq!(m.bus.clock - clock, m.cpu.processor_cycles - cycles);
        // py65's reset charges nothing, on either clock
        m.cpu.real_chip = false;
        let clock = m.bus.clock;
        m.reset_cpu();
        assert_eq!((m.bus.clock, m.cpu.processor_cycles), (clock, 0));
    }

    /// The `io` bank reads the chips as the CPU would with I/O banked in: colour RAM with
    /// the VIC's byte in its upper bits, $DE00 the VIC's byte.
    #[test]
    fn the_io_bank_reads_as_a_cpu_read_does() {
        let mut b = bus();
        b.ram[..0x4000].fill(0xab); // whatever the VIC reads in this cycle
        b.color[0] = 5;
        b.write(1, 0x37);
        let (color, open) = (b.read_copy(0xd800), b.read_copy(0xde00));
        assert_eq!((color, open), (0xa5, 0xab));
        b.write(1, 0x33);
        assert_eq!((b.read_copy_bank(Bank::Io, 0xd800), b.read_copy_bank(Bank::Io, 0xde00)), (color, open));
        assert_eq!(b.peek_bank(Bank::Io, 0xd800), 5);
    }

    #[test]
    fn typed_keys_wait_in_a_queue_until_the_buffer_is_empty() {
        let mut b = bus();
        // nothing goes in while the KERNAL is still starting
        b.queue_keys(b"LOAD\"LOADER\",8,1\r");
        b.tick(KEYS_FROM - CYCLES_PER_FRAME / 2);
        assert_eq!((b.ram[0xc6], b.key_queue.len()), (0, 17));
        b.tick(2 * CYCLES_PER_FRAME);
        assert_eq!((b.ram[0xc6], &b.ram[0x277..0x281]), (10, &b"LOAD\"LOADE"[..]));
        // the program reads them; the rest goes in at the next frame start, not before
        b.ram[0xc6] = 0;
        b.tick(100);
        b.queue_keys(b"");
        assert_eq!(b.ram[0xc6], 0);
        b.tick(CYCLES_PER_FRAME);
        assert_eq!((b.ram[0xc6], &b.ram[0x277..0x27e]), (7, &b"R\",8,1\r"[..]));
        // nothing is overwritten while the buffer holds keys
        b.queue_keys(b"X");
        b.tick(2 * CYCLES_PER_FRAME);
        assert_eq!((b.ram[0xc6], b.key_queue.len()), (7, 1));
    }

    #[test]
    fn roms_check_sizes() {
        assert!(Roms::new(&[0; 8191], &[0; 8192], &[0; 4096]).is_err());
        assert!(Roms::new(&[0; 8192], &[0; 8192], &[0; 4097]).is_err());
    }

    #[test]
    fn cia_request_survives_mask_clear_and_read_clears_it() {
        let mut b = bus();
        b.write(0xdc0d, 0x81); // enable timer A
        b.write(0xdc04, 10);
        b.write(0xdc05, 0);
        b.write(0xdc0e, 0x11); // load + start
        b.tick(3 + 10);
        assert!(!b.irq_line(), "three cycles of start delay, then 10 down to 0");
        b.tick(1);
        assert!(b.irq_line());
        b.write(0xdc0d, 0x01); // mask off: the request stays
        assert!(b.irq_line());
        assert_eq!(b.peek(0xdc0d), 0x81, "peek has no side effect");
        assert_eq!(b.read(0xdc0d), 0x81);
        assert!(!b.irq_line());
        b.tick(1);
        assert_eq!(b.peek(0xdc0d), 0x81, "an 8521 shows its flags for one more cycle");
        b.tick(1);
        assert_eq!(b.read(0xdc0d), 0x00);
    }

    #[test]
    fn cia_enabling_a_pending_source_raises_the_request() {
        let mut b = bus();
        b.write(0xdc0d, 0x7f);
        b.write(0xdc04, 5);
        b.write(0xdc05, 0);
        b.write(0xdc0e, 0x19); // one-shot
        b.tick(3 + 6);
        assert!(!b.irq_line());
        assert_eq!(b.peek(0xdc0d), 0x01);
        b.write(0xdc0d, 0x81);
        b.tick(1);
        assert!(!b.irq_line(), "the line falls in the cycle after the write");
        assert_eq!(b.peek(0xdc0d), 0x81);
        b.tick(1);
        assert!(b.irq_line());
    }

    #[test]
    fn nmi_is_one_edge_until_icr_is_read() {
        let mut b = bus();
        b.write(0xdd0d, 0x81);
        b.write(0xdd04, 3);
        b.write(0xdd05, 0);
        b.write(0xdd0e, 0x11);
        b.tick(3 + 4);
        assert!(b.take_nmi());
        b.tick(40); // more underflows, line still low: no new edge
        assert!(!b.take_nmi());
        b.read(0xdd0d);
        b.tick(4);
        assert!(b.take_nmi());
    }

    #[test]
    fn port_inputs_read_as_pullups() {
        let mut b = bus();
        b.write(0, 0x00); // all inputs
        b.write(1, 0x00);
        assert_eq!(b.read(1), 0x17);
        b.write(0, 0x2f);
        b.write(1, 0x30); // all banking bits low, as outputs: RAM everywhere
        assert_eq!(b.read(1), 0x30);
        b.ram[0xe000] = 0x42;
        assert_eq!(b.read(0xe000), 0x42);
    }

    #[test]
    fn raster_compare_fires_on_its_rising_edge() {
        let mut b = bus();
        b.vic_latch = 0;
        b.tick(CYCLES_PER_LINE * 100 + 5);
        assert_eq!(b.line, 100);
        b.write(0xd012, 100);
        b.tick(1); // compared from the next cycle
        assert_eq!(b.peek(0xd019) & 1, 1);
        b.write(0xd019, 1);
        b.write(0xd012, 100); // still matching: no edge
        b.tick(1);
        assert_eq!(b.peek(0xd019) & 1, 0);
        b.write(0xd012, 101); // away and back in the same cycle: never compared, no edge
        b.write(0xd012, 100);
        b.tick(1);
        assert_eq!(b.peek(0xd019) & 1, 0);
        b.write(0xd012, 101); // away for a cycle, then back: an edge, a second interrupt
        b.tick(1);
        b.write(0xd012, 100);
        b.tick(1);
        assert_eq!(b.peek(0xd019) & 1, 1);
        // matching up to the line's last cycle, then the next line's number: no edge
        b.write(0xd019, 1);
        b.tick(CYCLES_PER_LINE - 1 - b.line_cycle);
        b.write(0xd012, 101);
        b.tick(2);
        assert_eq!((b.line, b.peek(0xd019) & 1), (101, 0));
        b.tick(CYCLES_PER_FRAME); // next frame, line 101 again
        assert_eq!(b.peek(0xd019) & 1, 1);
    }

    /// Two one-pixel sprites overlapping at (x, y), sprite data at $3000.
    fn sprite_pair(b: &mut C64Bus, y: u8, x: u8) {
        b.write(0xd018, 0x18);
        b.write(0xd015, 3);
        for s in 0..2 {
            b.write(0xd000 + 2 * s, x);
            b.write(0xd001 + 2 * s, y);
            b.ram[0x7f8 + s as usize] = 0xc0;
        }
        b.ram[0x3000] = 0x80;
    }

    fn tick_to(b: &mut C64Bus, line: u64, cycle: u64) {
        while b.clock < line * CYCLES_PER_LINE + cycle {
            b.tick(1);
        }
    }

    #[test]
    fn a_collision_acknowledged_mid_line_raises_nothing_more() {
        // the collision is drawn in line 101's cycle 26: by cycle 40 it is latched, and
        // its acknowledgement leaves no interrupt for the line's end
        let mut b = bus();
        sprite_pair(&mut b, 100, 100);
        b.write(0xd01a, 4);
        tick_to(&mut b, 101, 40);
        b.exact = true;
        assert_eq!(b.read(0xd019) & 4, 4);
        b.write(0xd019, 4);
        tick_to(&mut b, 102, 1);
        assert_eq!(b.read(0xd019) & 4, 0);
        assert!(!b.irq_line());
    }

    #[test]
    fn late_detection_keeps_an_earlier_acknowledgement() {
        // detection starts only when the interrupt is enabled, after the program
        // acknowledged it: the replayed collision fills $D01E but raises nothing
        let mut b = bus();
        sprite_pair(&mut b, 100, 100);
        tick_to(&mut b, 130, 10);
        b.write(0xd015, 0);
        b.write(0xd019, 4);
        b.tick(6);
        b.write(0xd01a, 4);
        assert!(!b.irq_line());
        assert_eq!(b.read(0xd01e), 3);
    }

    #[test]
    fn line_0_compares_in_its_second_cycle() {
        let mut b = bus();
        b.write(0xd012, 0);
        b.tick(CYCLES_PER_LINE); // off line 0
        while (b.line, b.line_cycle) != (0, 0) {
            b.tick(1);
        }
        b.write(0xd019, 1);
        assert_eq!(b.peek(0xd019) & 1, 0, "cycle 0 still compares 311");
        b.write(0xd019, 1); // an acknowledgement now does not stop it
        b.tick(1);
        assert_eq!(b.peek(0xd019) & 1, 1);
        // a new compare value written in cycle 0 is the one compared in cycle 1
        b.write(0xd019, 1);
        b.tick(CYCLES_PER_FRAME - 1);
        assert_eq!(b.line_cycle, 0);
        b.write(0xd012, 10);
        b.tick(2);
        assert_eq!(b.peek(0xd019) & 1, 0);
        // power-on: line 0 matches compare 0 at once
        assert_eq!(bus().peek(0xd019) & 1, 1);
    }

    #[test]
    fn badline_needs_den_at_line_0x30() {
        let mut b = bus();
        b.vic[0x11] = 0x03; // DEN off
        b.tick(CYCLES_PER_LINE * 0x31);
        b.write(0xd011, 0x13); // DEN on after line $30: no badlines this frame
        let s = b.stolen;
        b.tick(CYCLES_PER_LINE * 100);
        assert_eq!(b.stolen, s);
        b.tick(CYCLES_PER_FRAME); // next frame: latched at $30
        assert!(b.stolen > s);
    }

    #[test]
    fn keyboard_scans_both_ways_and_joystick2_selects() {
        let mut b = bus();
        b.keys[1] &= !(1 << 3); // column 1, row 3 down
        b.write(0xdc02, 0xff); // PA out
        b.write(0xdc03, 0x00); // PB in
        b.write(0xdc00, !0x02);
        assert_eq!(b.read(0xdc01), !0x08);
        b.write(0xdc00, !0x04);
        assert_eq!(b.read(0xdc01), 0xff);
        // reversed: drive rows, read columns
        b.write(0xdc02, 0x00);
        b.write(0xdc03, 0xff);
        b.write(0xdc01, !0x08);
        assert_eq!(b.read(0xdc00), !0x02);
        // joystick 2 "down" pulls PA bit 1 low, which selects column 1
        b.write(0xdc02, 0xff);
        b.write(0xdc03, 0x00);
        b.write(0xdc00, 0xff);
        b.joy2 = !0x02;
        assert_eq!(b.read(0xdc01), !0x08);
    }

    #[test]
    fn light_pen_and_collision_registers_ignore_writes() {
        let mut b = bus();
        b.write(0xd013, 0x55);
        b.write(0xd014, 0x66);
        assert_eq!(b.read(0xd013), 0);
        assert_eq!(b.read(0xd014), 0);
        b.write(0xd01e, 0xff);
        b.write(0xd01f, 0xff);
        assert_eq!(b.peek(0xd01e), 0);
        assert_eq!(b.peek(0xd01f), 0);
        two_overlapping_sprites(&mut b);
        b.collisions = true;
        b.tick(CYCLES_PER_FRAME);
        b.write(0xd01e, 0x00); // a populated register is not cleared by a write either
        assert_eq!(b.peek(0xd01e), 0x03);
    }

    fn two_overlapping_sprites(b: &mut C64Bus) {
        b.write(0xd018, 0x14); // screen $0400, sprite pointers $07F8
        b.write(0xd015, 0x03);
        for n in 0..2 {
            b.write(0xd000 + 2 * n, 100);
            b.write(0xd001 + 2 * n, 100);
            b.ram[0x07f8 + n as usize] = 0x80; // data at $2000
        }
        b.ram[0x2000..0x2040].fill(0xff);
    }

    /// Run to the start of raster line `line` (in this frame or the next).
    fn to_line(b: &mut C64Bus, line: u16) {
        b.tick(1);
        while b.line == line {
            b.tick(1); // already in that line: go round the frame
        }
        while b.line != line {
            b.tick(1);
        }
    }

    /// Let two whole frames run (ending at the start of a frame) and draw the last one.
    fn frames(b: &mut C64Bus) -> (u8, u8) {
        to_line(b, 0);
        to_line(b, 0);
        b.draw()
    }

    #[test]
    fn drawing_never_touches_collisions() {
        let mut b = bus();
        two_overlapping_sprites(&mut b);
        assert_eq!(frames(&mut b).0, 0x03, "draw sees the collision");
        assert_eq!(b.peek(0xd01e), 0, "but the register stays clear without `collisions`");
        assert!(!b.irq_line());
        assert!(!b.collisions, "nothing has asked for them");
    }

    /// Collisions are found from the first read of $D01E/$D01F on, or from the first
    /// enabling of their interrupt; that first time the last frame's lines count.
    #[test]
    fn collisions_start_when_a_program_looks_at_them() {
        let mut b = bus();
        two_overlapping_sprites(&mut b); // overlapping on lines 101..121
        frames(&mut b);
        b.tick(CYCLES_PER_LINE * 50);
        assert_eq!(b.read(0xd01e), 0x03, "the first read sees the last frame's collision");
        assert!(b.collisions);
        assert_eq!(b.read(0xd01e), 0x00, "and clears it");
        b.tick(CYCLES_PER_FRAME);
        assert_eq!(b.read(0xd01e), 0x03, "from then on found line by line");

        let mut b = bus();
        two_overlapping_sprites(&mut b);
        frames(&mut b);
        b.write(0xd01a, 0x04);
        assert!(b.collisions && b.irq_line(), "enabling the interrupt: the latched collision fires");
    }

    #[test]
    fn collisions_are_found_line_by_line_and_rearm() {
        let mut b = bus();
        two_overlapping_sprites(&mut b); // overlapping on lines 101..121
        b.write(0xd01a, 0x04);
        b.tick(CYCLES_PER_LINE * 150);
        assert_eq!(b.peek(0xd01e), 0x03, "readable on line 150 of the same frame");
        assert!(b.irq_line(), "sprite-sprite collision interrupt");
        b.write(0xd019, 0x04); // acknowledge
        assert!(!b.irq_line());
        b.tick(CYCLES_PER_FRAME); // register still set: no new interrupt
        assert!(!b.irq_line());
        assert_eq!(b.read(0xd01e), 0x03);
        assert_eq!(b.read(0xd01e), 0x00, "reading clears it");
        b.tick(CYCLES_PER_FRAME); // the next collision interrupts again
        assert!(b.irq_line());
    }

    #[test]
    fn raster_split_and_multiplexed_sprite_in_one_frame() {
        let mut b = bus();
        b.write(0xd011, 0x1b);
        b.write(0xd016, 0x08);
        b.write(0xd018, 0x14);
        b.write(0xd021, 6);
        b.write(0xd015, 0x01);
        b.write(0xd000, 100);
        b.write(0xd001, 60);
        b.write(0xd027, 1);
        b.ram[0x07f8] = 0x81;
        b.ram[0x2040..0x2080].fill(0xff);
        frames(&mut b);
        to_line(&mut b, 100); // new background, sprite moved down
        b.write(0xd021, 2);
        b.write(0xd001, 150);
        to_line(&mut b, 0);
        b.draw();
        let at = |b: &C64Bus, x: usize, raster: usize| b.picture()[(raster - FIRST_LINE as usize) * PIC_W + x];
        assert_eq!(at(&b, 200, 99), 6, "above the split");
        assert_eq!(at(&b, 200, 101), 2, "below the split");
        assert_eq!(at(&b, 108, 61), 1, "sprite at its first position");
        assert_eq!(at(&b, 108, 151), 1, "and again further down in the same frame");
    }

    #[test]
    fn sprites_are_21_lines_high_or_42_expanded() {
        let mut b = bus();
        b.write(0xd011, 0x1b);
        b.write(0xd018, 0x14);
        b.write(0xd015, 0x03);
        b.write(0xd017, 0x02); // sprite 1 Y-expanded
        for n in 0..2u16 {
            b.write(0xd000 + 2 * n, 60 + 100 * n as u8);
            b.write(0xd001 + 2 * n, 100);
            b.write(0xd027 + n, 1);
            b.ram[0x07f8 + n as usize] = 0x81;
        }
        b.ram[0x2040..0x2080].fill(0xff);
        frames(&mut b);
        let lit = |b: &C64Bus, x: usize| {
            (0..LINES_PER_FRAME as usize)
                .filter(|&r| (FIRST_LINE as usize..FIRST_LINE as usize + PIC_H).contains(&r))
                .filter(|&r| b.picture()[(r - FIRST_LINE as usize) * PIC_W + x] == 1)
                .collect::<Vec<_>>()
        };
        assert_eq!(lit(&b, 68), (101..122).collect::<Vec<_>>());
        assert_eq!(lit(&b, 168), (101..143).collect::<Vec<_>>());
    }

    #[test]
    fn a_picture_shows_the_lines_the_beam_has_finished() {
        let mut b = bus();
        b.write(0xd011, 0x1b);
        b.write(0xd021, 6);
        frames(&mut b);
        b.write(0xd021, 2);
        to_line(&mut b, 200);
        b.draw();
        let at = |b: &C64Bus, raster: usize| b.picture()[(raster - FIRST_LINE as usize) * PIC_W + 200];
        assert_eq!(at(&b, 150), 2, "this frame");
        assert_eq!(at(&b, 220), 6, "still the frame before");
    }

    #[test]
    fn display_switched_on_after_line_0x30_stays_idle() {
        let mut b = bus();
        b.write(0xd018, 0x18);
        b.ram[0x0400..0x07e8].fill(1);
        b.ram[0x2008..0x2010].fill(0xff); // character 1: solid
        b.color.fill(1);
        b.ram[0x3fff] = 0;
        b.write(0xd015, 0x01);
        b.write(0xd000, 100);
        b.write(0xd001, 100);
        b.ram[0x07f8] = 0x81;
        b.ram[0x2040..0x2080].fill(0xff);
        b.write(0xd021, 6);
        b.write(0xd011, 0x0b); // DEN off through line $30
        frames(&mut b);
        to_line(&mut b, 0x31);
        let stolen = b.stolen;
        b.write(0xd011, 0x1b); // on in line $31: no badlines, idle graphics this frame
        to_line(&mut b, 0);
        assert_eq!(b.stolen - stolen, 21 * 5, "no badlines: only the sprite's 21 fetches stop the CPU");
        let (_, sb) = b.draw();
        assert_eq!(sb, 0, "no graphics to collide with");
        assert_eq!(b.picture()[(120 - FIRST_LINE as usize) * PIC_W + 250], 6, "background, not the characters");
    }

    #[test]
    fn lowest_sprite_priority_decides_against_graphics() {
        let mut b = bus();
        b.write(0xd011, 0x1b);
        b.write(0xd016, 0x08);
        b.write(0xd018, 0x18); // screen $0400, characters $2000
        b.ram[0x0400..0x07e8].fill(1);
        b.ram[0x2008..0x2010].fill(0xff); // character 1: solid
        b.color.fill(7);
        b.write(0xd015, 0x03);
        for n in 0..2u16 {
            b.write(0xd000 + 2 * n, 100);
            b.write(0xd001 + 2 * n, 100);
            b.ram[0x07f8 + n as usize] = 0x81; // data at $2040
        }
        b.ram[0x2040..0x2080].fill(0xff);
        b.write(0xd027, 5);
        b.write(0xd028, 6);
        b.write(0xd01b, 0x01); // sprite 0 behind graphics, sprite 1 in front
        frames(&mut b);
        assert_eq!(b.picture()[85 * PIC_W + 108], 7, "graphics, since the winning sprite 0 is behind");
    }

    #[test]
    fn timer_b_counts_timer_a_underflows() {
        // A with latch 9 underflows every 10 cycles after its start delay; B (latch 2)
        // every third underflow of A, in both modes ($40: A's underflows; $60: those while
        // CNT is high, which it always is)
        for crb in [0x51, 0x71] {
            let mut b = bus();
            b.write(0xdc04, 9);
            b.write(0xdc05, 0);
            b.write(0xdc06, 2);
            b.write(0xdc07, 0);
            b.write(0xdc0d, 0x82);
            b.write(0xdc0f, crb); // load, start, count timer A underflows
            b.write(0xdc0e, 0x11);
            let (mut a_at, mut b_at) = (Vec::new(), Vec::new());
            for t in 1..=100 {
                b.tick(1);
                let icr = &mut b.cia1.icr_data;
                if *icr & 1 != 0 {
                    a_at.push(t);
                }
                if *icr & 2 != 0 {
                    b_at.push(t);
                }
                *icr &= !3;
            }
            assert_eq!(a_at, [12, 22, 32, 42, 52, 62, 72, 82, 92], "crb {crb:02x}");
            assert_eq!(b_at, [33, 63, 93], "crb {crb:02x}");
            assert!(b.irq_line());
        }
    }

    #[test]
    fn io_reads_see_the_cycles_before_the_access() {
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        m.bus.ram.fill(0);
        m.bus.ram[0x1000..0x1003].copy_from_slice(&[0xad, 0x0d, 0xdc]); // LDA $DC0D
        m.cpu.pc = 0x1000;
        m.cpu.real_chip = true;
        m.cpu.p |= INTERRUPT;
        m.bus.write(0xdc0d, 0x7f); // all masked
        m.bus.write(0xdc04, 1);
        m.bus.write(0xdc05, 0);
        m.bus.write(0xdc0e, 0x19); // one-shot
        m.bus.tick(3); // the start delay: it underflows 2 cycles from now, before the read in cycle 4
        let from = m.bus.clock;
        m.step();
        assert_eq!(m.cpu.a, 0x01, "the read sees the underflow");
        assert_eq!(m.bus.clock - from, 4);
        m.bus.tick(2);
        assert_eq!(m.bus.peek(0xdc0d), 0x00, "and acknowledges it");
    }

    #[test]
    fn a_timer_started_with_a_load_reads_its_latch_for_three_cycles() {
        let mut b = bus();
        b.write(0xdc04, 100);
        b.write(0xdc05, 0);
        b.tick(2); // a stopped timer takes the latch, two cycles after the high byte
        assert_eq!(b.peek(0xdc04), 100);
        b.write(0xdc0e, 0x11);
        let mut seen = Vec::new();
        for _ in 0..6 {
            b.tick(1);
            seen.push(b.peek(0xdc04));
        }
        assert_eq!(seen, [100, 100, 100, 99, 98, 97]);
        b.write(0xdc0e, 0x01); // running already, no load: nothing changes
        b.tick(1);
        assert_eq!(b.peek(0xdc04), 96);
        // stopped, it counts once more; started without a load, it waits two cycles
        b.write(0xdc0e, 0x00);
        b.tick(5);
        assert_eq!(b.peek(0xdc04), 94);
        b.write(0xdc0e, 0x01);
        let seen: Vec<u8> = (0..4).map(|_| (b.tick(1), b.peek(0xdc04)).1).collect();
        assert_eq!(seen, [94, 94, 93, 92]);
    }

    #[test]
    fn a_timer_never_reads_0_and_its_period_is_the_latch_plus_1() {
        let mut b = bus();
        b.write(0xdc04, 2);
        b.write(0xdc05, 0);
        b.write(0xdc0e, 0x11);
        b.tick(4);
        let seen: Vec<u8> = (0..9).map(|_| (b.tick(1), b.peek(0xdc04)).1).collect();
        assert_eq!(seen, [2, 2, 1, 2, 2, 1, 2, 2, 1]);
    }

    /// The ICR and the interrupt line cycle by cycle around a one-shot timer's underflow.
    fn icr_and_line(old: bool) -> Vec<(u8, bool)> {
        let mut b = bus();
        b.set_old_cias(old);
        b.write(0xdc0d, 0x81);
        b.write(0xdc04, 2);
        b.write(0xdc05, 0);
        b.write(0xdc0e, 0x19);
        b.tick(3);
        (0..4).map(|_| (b.tick(1), (b.peek(0xdc0d), b.irq_line())).1).collect()
    }

    #[test]
    fn the_6526_pulls_its_line_a_cycle_later_than_the_8521() {
        // the 8521: nothing, then everything at once (bit 7 shows in the cycle the line falls in)
        assert_eq!(icr_and_line(false), [(0x00, false), (0x81, false), (0x81, true), (0x81, true)]);
        // the 6526: the timer's bit alone for one cycle
        assert_eq!(icr_and_line(true), [(0x00, false), (0x01, false), (0x81, false), (0x81, true)]);
    }

    #[test]
    fn an_icr_read_in_the_cycle_the_line_falls_still_lets_an_nmi_pass() {
        let mut b = bus();
        b.write(0xdd0d, 0x81);
        b.write(0xdd04, 2);
        b.write(0xdd05, 0);
        b.write(0xdd0e, 0x19);
        while b.peek(0xdd0d) == 0 {
            b.tick(1);
        }
        assert_eq!(b.read(0xdd0d), 0x81, "the line falls in this cycle");
        b.tick(2); // low for one cycle
        assert_eq!(b.peek(0xdd0d), 0x00);
        assert!(b.take_nmi(), "the edge has happened");
        // a read one cycle earlier acknowledges before the line falls: no NMI
        let mut b = bus();
        b.set_old_cias(true);
        b.write(0xdd0d, 0x81);
        b.write(0xdd04, 2);
        b.write(0xdd05, 0);
        b.write(0xdd0e, 0x19);
        while b.peek(0xdd0d) == 0 {
            b.tick(1);
        }
        assert_eq!(b.read(0xdd0d), 0x01, "the 6526 shows the timer's bit a cycle before its line falls");
        b.tick(4);
        assert!(!b.take_nmi());
    }

    #[test]
    fn cia2_port_a_without_a_drive_reads_as_vices() {
        let mut b = bus();
        assert_eq!(b.peek(0xdd00), 0xff, "power-up: VICE's bus copy is all ones");
        assert_eq!(b.read(0xdd00), 0xff);
        b.write(0xdd02, 0xff);
        b.write(0xdd00, 0x07);
        // CLK IN and DATA IN are the released outputs, ORed over the output latch
        assert_eq!(b.read(0xdd00), 0xc7);
        assert_eq!(b.peek(0xdd00), 0xc7);
        b.write(0xdd00, 0x37);
        assert_eq!(b.read(0xdd00), 0x37);
        b.write(0xdd02, 0x3f);
        b.write(0xdd00, 0x17);
        assert_eq!((b.read(0xdd00), b.peek(0xdd00)), (0x97, 0x97));
    }

    #[test]
    fn floating_port_bits_keep_their_last_level() {
        let mut b = bus();
        b.write(0, 0xff);
        b.write(1, 0xff);
        b.write(0, 0x00); // all inputs: 0-2 and 4 are pulled up, 5 reads low, 3 6 7 stay
        assert_eq!(b.read(1), 0xdf);
        b.write(0, 0xff);
        b.write(1, 0x00);
        b.write(0, 0x00);
        assert_eq!(b.read(1), 0x17);
    }

    #[test]
    fn an_nmi_during_brk_takes_it_over_or_waits_for_the_handlers_first_instruction() {
        let mut outcomes = String::new();
        for latch in 0..16u8 {
            let mut m = machine(&[0xea, 0xea, 0xea, 0xea, 0x00, 0xea, 0xea]); // BRK at $1004
            m.bus.ram[0x2000..0x2010].fill(0xea); // the BRK handler: NOPs
            m.bus.ram[0xfffa..=0xfffb].copy_from_slice(&[0x00, 0x30]); // NMI handler at $3000
            m.bus.write(0xdc0d, 0x7f);
            m.bus.write(0xdd0d, 0x81);
            m.bus.write(0xdd04, latch);
            m.bus.write(0xdd05, 0);
            m.bus.write(0xdd0e, 0x19);
            while m.cpu.pc != 0x3000 {
                m.step();
            }
            let sp = 0x0100 + m.cpu.sp as usize;
            let ret = m.bus.ram[sp + 2] as u16 | (m.bus.ram[sp + 3] as u16) << 8;
            outcomes.push(match (ret, m.bus.ram[sp + 1] & 0x10 != 0) {
                (0x1000..=0x1004, false) => 'b', // before the BRK
                (0x1006, true) => 'T',           // taken over: BRK's return address and B flag, NMI's handler
                (0x2001, false) => '1',          // after the BRK handler's first instruction
                (0x2002, false) => '2',
                (0x2003, false) => '3',
                _ => '?',
            });
        }
        // taken over when the line falls from one cycle before the BRK to its fourth cycle;
        // in its last three cycles and the handler's first instruction's first cycle: after that instruction
        assert_eq!(outcomes, "bbbbTTTTT1111223");
    }

    /// A bus on a badline (line $33 with the display on), at the line's first cycle.
    fn on_a_badline() -> C64Bus {
        let mut b = bus();
        b.write(0xd011, 0x1b);
        to_line(&mut b, 0);
        to_line(&mut b, 0x33);
        assert!(b.vl.badline);
        b
    }

    #[test]
    fn tod_registers_stop_start_latch_and_alarm() {
        let mut b = bus();
        let tenth = 5 * Video::Pal.clock_hz() / Video::Pal.mains_hz() + 100; // 50 Hz, with room
        b.write(0xdc0e, 0x80);
        b.write(0xdc0b, 0x12); // 12 into the time flips AM/PM: 12 PM
        assert_eq!(b.read(0xdc0b), 0x92); // (latches)
        assert_eq!(b.read(0xdc08), 0); // (releases)
        b.write(0xdc08, 0); // starts the clock
        b.tick(tenth);
        assert_eq!((b.read(0xdc0b), b.read(0xdc08)), (0x92, 1));
        // reading the hours latches: the counters go on, the CPU sees the old time
        b.read(0xdc0b);
        b.tick(tenth);
        assert_eq!(b.read(0xdc08), 1, "latched");
        assert_eq!(b.read(0xdc08), 2, "released by the tenths read before");
        // writing the hours stops it, the tenths start it again
        b.write(0xdc0b, 0x01);
        b.tick(3 * tenth);
        assert_eq!(b.read(0xdc08), 2);
        // the alarm (CRB bit 7): 01:00:00.4 with the interrupt enabled pulls the line
        b.write(0xdc0f, 0x80);
        for (r, v) in [(0xdc0b, 1), (0xdc0a, 0), (0xdc09, 0), (0xdc08, 4)] {
            b.write(r, v);
        }
        b.write(0xdc0f, 0);
        b.write(0xdc0d, 0x7f);
        b.read(0xdc0d);
        b.write(0xdc0d, 0x84);
        for (r, v) in [(0xdc0b, 1), (0xdc0a, 0), (0xdc09, 0), (0xdc08, 2)] {
            b.write(r, v);
        }
        b.tick(tenth);
        assert!(!b.irq_line());
        b.tick(tenth);
        assert!(b.irq_line(), "alarm at 01:00:00.4");
        assert_eq!(b.read(0xdc0d), 0x84);
        // the serial data register reads back what was written (no CNT edges shift it)
        b.write(0xdd0c, 0x5a);
        assert_eq!(b.read(0xdd0c), 0x5a);
    }

    #[test]
    fn colour_ram_powers_up_with_vices_pattern() {
        let b = bus();
        assert_eq!(b.color[..8], [4, 0xf, 1, 0xb, 0, 0xb, 3, 0xf]);
        assert_eq!(b.color[0x3e8..0x3f0], [2, 0xf, 8, 7, 0, 0xf, 4, 0xf], "$DBE8: never cleared");
        assert_eq!(b.color[0x3ff], 0xc);
    }

    #[test]
    fn a_badline_stops_a_reading_cpu_for_43_cycles() {
        let mut b = on_a_badline();
        let (clock, stolen) = (b.clock, b.stolen);
        b.tick(11); // cycles 0-10 run
        assert_eq!((b.line_cycle, b.stolen - stolen), (11, 0));
        b.tick(1); // the next read waits for cycle 54, then runs
        assert_eq!((b.line_cycle, b.stolen - stolen, b.clock - clock), (55, 43, 55));
        to_line(&mut b, 0x34);
        assert_eq!(b.stolen - stolen, 43, "the next line is not a badline");
    }

    #[test]
    fn writes_still_go_through_while_ba_is_low() {
        // An instruction whose cycles 2-4 are writes (BRK, an interrupt). BA falls in cycle
        // 11: started in cycle 9 all three writes go through and the read after them waits
        // 40 cycles; started earlier fewer do; started in cycle 10 its second read waits.
        for (start, expect_stolen) in [(9u64, 40), (8, 41), (7, 42), (6, 43), (10, 43)] {
            let mut b = on_a_badline();
            b.tick(start);
            let stolen = b.stolen;
            // the 7 bus cycles of an interrupt entry, one per access
            b.exact = true;
            b.read(0x1000);
            b.read(0x1000);
            for sp in [0x1ff, 0x1fe, 0x1fd] {
                b.write(sp, 0);
            }
            b.read(0xfffe);
            b.read(0xffff);
            assert_eq!(b.stolen - stolen, expect_stolen, "started at cycle {start}");
        }
    }

    #[test]
    fn sprites_stop_the_cpu_around_their_fetches() {
        let per_line = |enabled: u8| {
            let mut b = bus();
            b.write(0xd011, 0x0b); // display off: no badlines
            b.write(0xd015, enabled);
            for n in 0..8 {
                b.write(0xd001 + 2 * n, 100);
            }
            to_line(&mut b, 0);
            to_line(&mut b, 105);
            let stolen = b.stolen;
            to_line(&mut b, 106);
            b.stolen - stolen
        };
        assert_eq!(per_line(0x00), 0);
        assert_eq!(per_line(0x01), 5, "sprite 0: cycles 54-58");
        assert_eq!(per_line(0x03), 7, "sprites 0 and 1 overlap: cycles 54-60");
        assert_eq!(per_line(0x80), 5, "sprite 7: cycles 5-9 of the next line");
        assert_eq!(per_line(0x08), 5, "sprite 3: cycles 60-62 and 0-1");
        assert_eq!(per_line(0x10), 5, "sprite 4: cycle 62 and 0-3");
        assert_eq!(per_line(0xff), 19, "all eight: cycles 54-62 and 0-9");
    }

    #[test]
    fn a_d011_write_begins_or_cancels_a_badline_in_mid_line() {
        // line $34 is no badline with YSCROLL 3; YSCROLL 4, written in cycle 6, makes it one
        let mut m = machine(&[0x8d, 0x11, 0xd0, 0xea, 0xea]); // STA $D011, NOP, NOP
        m.cpu.a = 0x1c;
        m.bus.write(0xd011, 0x1b);
        to_line(&mut m.bus, 0);
        to_line(&mut m.bus, 0x34);
        assert!(!m.bus.vl.badline && m.bus.vl.rc == 1);
        m.bus.tick(3);
        m.step(); // the write is in cycle 6
        let stolen = m.bus.stolen;
        m.step(); // cycles 7-8
        m.step(); // 9-10
        m.bus.tick(1); // the read in cycle 11 waits
        assert_eq!((m.bus.stolen - stolen, m.bus.line_cycle, m.bus.vl.rc), (43, 55, 0));

        // the other way round: line $33's badline is taken back before BA falls
        let mut b = on_a_badline();
        b.tick(6);
        b.write(0xd011, 0x1c);
        let stolen = b.stolen;
        b.tick(20);
        assert_eq!((b.stolen - stolen, b.vl.matrix_due), (0, false));
    }

    #[test]
    fn a_badline_begun_after_the_first_fetch_reads_ff_for_three_characters() {
        let mut m = machine(&[0x8d, 0x11, 0xd0, 0x07]); // STA $D011, then an opcode ending in 7
        m.cpu.a = 0x1c;
        m.bus.write(0xd011, 0x1b);
        to_line(&mut m.bus, 0);
        to_line(&mut m.bus, 0x34);
        m.bus.vl.codes = [1; 40];
        m.bus.tick(17);
        let stolen = m.bus.stolen;
        m.step(); // its write is in cycle 20: BA from 21 to 53, fetches from column 7 on
        m.bus.read(m.cpu.pc); // the next opcode fetch: waits
        assert_eq!(m.bus.stolen - stolen, 33);
        assert_eq!(m.bus.vl.codes[..11], [1, 1, 1, 1, 1, 1, 1, 0xff, 0xff, 0xff, 0]);
        assert_eq!(m.bus.vl.colors[7..10], [7, 7, 7], "the low half of the next opcode");
    }

    #[test]
    fn a_write_the_vic_delays_comes_after_the_character_fetch() {
        // INC on the first screen cell of a badline: started in cycle 7 it writes in cycles
        // 11 and 12 and the fetch sees it; started in cycle 8 its last read waits for the VIC
        for (start, seen) in [(7, 1), (8, 0)] {
            let mut m = machine(&[0xee, 0x00, 0x04]);
            m.bus.write(0xd018, 0x10);
            let cell = (m.bus.vic_bank() + m.bus.screen_base()) as usize;
            m.bus.ram[0x1001..0x1003].copy_from_slice(&(cell as u16).to_le_bytes());
            m.bus.write(0xd011, 0x1b);
            to_line(&mut m.bus, 0);
            to_line(&mut m.bus, 0x33);
            m.bus.tick(start);
            m.step();
            m.bus.tick(1); // a read: waits until the fetches are over
            assert_eq!((m.bus.vl.codes[0], m.bus.ram[cell]), (seen, 1), "started in cycle {start}");
        }
    }

    #[test]
    fn a_register_read_the_vic_delays_reads_late() {
        // sprite 3 holds BA low in cycles 60-62 and 0-1. LDA $D012 started in cycle 57 has
        // its read in cycle 60: it waits and reads the next line
        let mut m = machine(&[0xad, 0x12, 0xd0]);
        m.bus.write(0xd011, 0x0b);
        m.bus.write(0xd015, 0x08);
        m.bus.write(0xd007, 100);
        to_line(&mut m.bus, 0);
        to_line(&mut m.bus, 105);
        while m.bus.line_cycle != 57 {
            m.bus.tick(1);
        }
        m.step();
        assert_eq!((m.cpu.a, m.bus.line, m.bus.line_cycle), (106, 106, 3));
    }

    #[test]
    fn the_shown_text_follows_the_character_set_the_vic_reads() {
        // a character ROM whose glyphs are all different: glyph c of set s is [s, c, c, ..]
        let mut chargen = [0u8; 4096];
        for (i, b) in chargen.iter_mut().enumerate() {
            *b = if i % 8 == 0 { (i >> 11) as u8 } else { (i >> 3) as u8 };
        }
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &chargen).unwrap());
        m.bus.ram[0x0400..0x0403].copy_from_slice(&[18, 69, 32]); // "rE " in the lower-case set
        m.bus.write(0xdd02, 0x03);
        m.bus.write(0xdd00, 0x03); // VIC bank 0
        let text = |m: &C64| (m.screen_text()[..3].to_string(), m.screen_text_shown()[..3].to_string());
        m.bus.write(0xd018, 0x14); // screen $0400, ROM upper-case set
        assert_eq!(text(&m), ("rE ".into(), "R. ".into()));
        m.bus.write(0xd018, 0x16); // ROM lower-case set
        assert_eq!(text(&m), ("rE ".into(), "rE ".into()));
        m.bus.ram[0x2000..0x2800].copy_from_slice(&chargen[..0x800]);
        m.bus.write(0xd018, 0x18); // a copy of the upper-case set in RAM at $2000
        assert_eq!(text(&m), ("rE ".into(), "R. ".into()));
        m.bus.ram[0x2008..0x2008 + 13 * 8].fill(0x55); // half its letters redrawn: a font of its own
        assert_eq!(text(&m), ("rE ".into(), "rE ".into()));
    }

    #[test]
    fn a_clone_runs_on_as_the_original_does_and_run_until_pc_stops_there() {
        // INC $3000; JMP $1000
        let mut m = machine(&[0xee, 0x00, 0x30, 0x4c, 0x00, 0x10]);
        m.bus.sid.start_audio(44_100);
        m.run_until(10_000);
        let mut c = m.clone();
        assert!(c.bus.sid.audio.is_some(), "the clone keeps the sound renderer");
        m.run_until(60_000);
        c.run_until(60_000);
        assert_eq!((c.bus.clock, c.cpu.pc, c.cpu.p, c.bus.ram[0x3000]), (m.bus.clock, m.cpu.pc, m.cpu.p, m.bus.ram[0x3000]));
        assert!(c.bus.ram[..] == m.bus.ram[..]);
        assert_eq!(c.bus.sid.audio.as_ref().unwrap().samples, m.bus.sid.audio.as_ref().unwrap().samples);
        let at = m.run_until_pc(0x1003, m.bus.clock + 100).unwrap();
        assert_eq!((m.cpu.pc, at), (0x1003, m.bus.clock));
        assert_eq!(m.run_until_pc(0x1003, m.bus.clock + 100), Ok(at), "already there");
        // the JMP at $1003 takes 3 cycles: $1000 is reached after a deadline 1 cycle away
        assert!(m.run_until_pc(0x1000, m.bus.clock + 1).is_err());
        assert_eq!(m.cpu.pc, 0x1000);
        let t = m.bus.clock;
        assert_eq!(m.run_until_pc(0x1003, t + 6), Ok(t + 6), "a deadline met exactly counts");
        assert!(m.run_until_pc(0x1234, m.bus.clock + 100).is_err());
    }

    /// A machine with a program at $1000, the timer interrupt of CIA 1 enabled and I clear.
    fn machine(program: &[u8]) -> C64 {
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        m.bus.ram.fill(0);
        m.bus.write(0x0001, 0x35); // I/O visible, RAM under the ROMs
        m.bus.write(0x0000, 0x2f);
        m.bus.ram[0x1000..0x1000 + program.len()].copy_from_slice(program);
        m.bus.ram[0xfffe..=0xffff].copy_from_slice(&[0x00, 0x20]); // IRQ handler at $2000
        m.bus.ram[0x2000] = 0xea;
        m.cpu.pc = 0x1000;
        m.cpu.p &= !INTERRUPT;
        m.cpu.real_chip = true;
        m.bus.write(0xdc0d, 0x81);
        m
    }

    /// The PCs at which the next instructions start, after starting a one-shot timer that
    /// reads 0 in the cycle `zero_in` cycles from now.
    fn pcs_with_irq(m: &mut C64, zero_in: u8, steps: usize) -> Vec<u16> {
        m.bus.write(0xdc04, zero_in);
        m.bus.write(0xdc05, 0);
        m.bus.write(0xdc0e, 0x19);
        m.bus.tick(3);
        (0..steps)
            .map(|_| {
                m.step();
                m.cpu.pc
            })
            .collect()
    }

    #[test]
    fn an_interrupt_needs_the_line_low_one_cycle_before_the_last() {
        let nops = [0xea; 8];
        // the timer reads 0 in cycle 0 of the first NOP (2 cycles): the line is low in that
        // cycle, the NOP decides in its last cycle (1), the interrupt follows it
        assert_eq!(pcs_with_irq(&mut machine(&nops), 0, 2), [0x2000, 0x2001]);
        // 0 in the NOP's last cycle: too late for it, the next NOP runs first
        assert_eq!(pcs_with_irq(&mut machine(&nops), 1, 3), [0x1001, 0x2000, 0x2001]);
    }

    #[test]
    fn a_taken_branch_decides_one_cycle_early() {
        // BNE +0 (taken, same page, 3 cycles), then NOPs. Z is clear after reset.
        let prog = [0xd0, 0x00, 0xea, 0xea, 0xea];
        assert_eq!(pcs_with_irq(&mut machine(&prog), 0, 2), [0x2000, 0x2001], "low from the first cycle");
        assert_eq!(pcs_with_irq(&mut machine(&prog), 1, 3), [0x1002, 0x2000, 0x2001], "low from the second: after the NOP");
        // a 3-cycle instruction that is not a branch (LDA $00) still takes that one
        let prog = [0xa5, 0x00, 0xea, 0xea, 0xea];
        assert_eq!(pcs_with_irq(&mut machine(&prog), 1, 2), [0x2000, 0x2001]);
    }

    #[test]
    fn cli_lets_one_more_instruction_run() {
        let mut m = machine(&[0x58, 0xea, 0xea]); // CLI NOP NOP
        m.cpu.p |= INTERRUPT;
        // the line is low long before the CLI
        assert_eq!(pcs_with_irq(&mut m, 0, 3), [0x1001, 0x2000, 0x2001], "after the NOP, not after the CLI");
        // SEI the other way round: the interrupt still comes after it, with I set in the pushed flags
        let mut m = machine(&[0x78, 0xea]);
        assert_eq!(pcs_with_irq(&mut m, 0, 1), [0x2000]);
        assert_eq!(m.bus.ram[0x0100 + m.cpu.sp as usize + 1] & INTERRUPT, INTERRUPT);
    }

    #[test]
    fn asl_d019_acknowledges_only_with_the_double_write() {
        for (double, pending_after) in [(false, true), (true, false)] {
            let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
            m.bus.ram.fill(0);
            m.cpu.real_chip = false; // py65's core, where the double write is a switch
            m.cpu.rmw_double_write = double;
            m.bus.ram[0x1000..0x1003].copy_from_slice(&[0x0e, 0x19, 0xd0]); // ASL $D019
            m.cpu.pc = 0x1000;
            m.cpu.p |= INTERRUPT;
            m.bus.write(0xd01a, 0x01);
            m.bus.write(0xd012, 0); // raster compare = current line: interrupt pending
            assert!(m.bus.irq_line());
            m.step();
            assert_eq!(m.bus.irq_line(), pending_after, "double write {double}");
        }
    }

    #[test]
    fn side_border_hides_but_does_not_stop_collisions() {
        let mut b = bus();
        b.write(0xd011, 0x1b);
        b.write(0xd016, 0x00); // 38 columns: display X 0..6 under the border
        b.write(0xd018, 0x18);
        b.write(0xd020, 2);
        b.ram[0x0400] = 1;
        b.ram[0x2008] = 0x80; // pixel at display X 0, line 0
        b.color[0] = 1;
        b.write(0xd015, 0x01);
        b.write(0xd000, 24);
        b.write(0xd001, 50);
        b.ram[0x07f8] = 0x81;
        b.ram[0x2040] = 0x80;
        let (_, sb) = frames(&mut b);
        assert_eq!(sb, 0x01);
        assert_eq!(b.picture()[TOP as usize * PIC_W + LEFT as usize], 2, "border on top");
    }

    #[test]
    fn pal_sprite_x_wraps_at_504() {
        let mut b = bus();
        b.write(0xd018, 0x14);
        b.ram[0x07f8] = 0x81;
        b.ram[0x07f9] = 0x82;
        b.write(0xd015, 0x03);
        b.write(0xd001, 100);
        b.write(0xd003, 100);
        // both at X=504: never displayed, so no collision
        b.ram[0x2040..0x20c0].fill(0xff);
        b.write(0xd010, 0x03);
        b.write(0xd000, 0xf8);
        b.write(0xd002, 0xf8);
        assert_eq!(frames(&mut b).0, 0);
        // sprite 0 at X=503 with only its second pixel meets sprite 1's first pixel at X=0
        b.ram[0x2040..0x20c0].fill(0);
        b.ram[0x2040] = 0x40;
        b.ram[0x2080] = 0x80;
        b.write(0xd010, 0x01);
        b.write(0xd000, 0xf7);
        b.write(0xd002, 0x00);
        assert_eq!(frames(&mut b).0, 0x03);
    }

    #[test]
    fn sprite_y_matches_again_256_lines_later() {
        let mut b = bus();
        b.write(0xd018, 0x14);
        b.ram[0x07f8] = 0x81;
        b.ram[0x07f9] = 0x81;
        b.ram[0x2040..0x2080].fill(0xff);
        b.write(0xd015, 0x03);
        b.write(0xd000, 100);
        b.write(0xd002, 100);
        b.write(0xd001, 0); // lines 1..21 and again 257..277
        b.write(0xd003, 255); // lines 256..276
        assert_eq!(frames(&mut b).0, 0x03);
    }

    #[test]
    fn idle_rows_use_the_mode_decoder() {
        let mut b = bus();
        b.write(0xd011, 0x3f); // bitmap, YSCROLL 7: display lines 0..3 are idle
        b.write(0xd016, 0x08);
        b.write(0xd021, 6);
        b.ram[0x3fff] = 0;
        frames(&mut b);
        assert_eq!(b.picture()[TOP as usize * PIC_W + LEFT as usize + 10], 0, "bitmap idle: black, not $D021");
    }

    #[test]
    fn keyboard_ghosting_spreads_through_keys() {
        let mut b = bus();
        b.keys[0] = 0xfe; // PA0-PB0
        b.keys[1] = 0xfc; // PA1-PB0, PA1-PB1
        b.write(0xdc02, 0x01);
        b.write(0xdc00, 0x00); // only PA0 driven low
        b.write(0xdc03, 0x00);
        assert_eq!(b.read(0xdc01), 0xfc);
        assert_eq!(b.read(0xdc00) & 0x02, 0);
    }

    #[test]
    fn keys_by_name_reach_the_matrix() {
        let mut b = bus();
        assert!(b.press("a"));
        assert!(!b.press("nonsense"));
        b.write(0xdc02, 0xff);
        b.write(0xdc03, 0x00);
        b.write(0xdc00, !0x02); // column 1
        assert_eq!(b.read(0xdc01), !0x04, "A is column 1, row 2");
        b.release_keys();
        assert_eq!(b.read(0xdc01), 0xff);
        // every name is unique
        let mut all: Vec<&str> = KEY_NAMES.iter().flatten().copied().collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 64);
    }

    #[test]
    fn port_resets_to_inputs() {
        let b = bus();
        assert_eq!(b.peek(0), 0);
        assert_eq!(b.peek(1), 0x17);
        assert_eq!(b.picture().len(), PIC_W * PIC_H);
    }

    #[test]
    fn border_covers_sprites_and_lowest_sprite_wins() {
        let mut b = bus();
        b.write(0xd011, 0x1b);
        b.write(0xd016, 0x08);
        b.write(0xd020, 2);
        two_overlapping_sprites(&mut b);
        b.write(0xd027, 5);
        b.write(0xd028, 6);
        frames(&mut b);
        // sprite at X=100, Y=100: picture x = 100+8, first line raster 101 -> picture y 85
        let at = |b: &C64Bus, x: usize, y: usize| b.picture[y * PIC_W + x];
        assert_eq!(at(&b, 108, 85), 5, "sprite 0 in front of sprite 1");
        assert_eq!(at(&b, 108, 84), 0, "first sprite line is Y+1");
        b.write(0xd000, 10); // into the left border
        b.write(0xd015, 0x01);
        frames(&mut b);
        assert_eq!(at(&b, 18, 85), 2, "border over sprite");
    }

    #[test]
    fn load_prg_validates() {
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        m.bus.ram.fill(0);
        assert!(m.load_prg(&[0x01, 0x08]).is_err());
        assert!(m.load_prg(&[0xfe, 0xff, 1, 2, 3]).is_err());
        assert_eq!(m.load_prg(&[0xfe, 0xff, 1, 2]), Ok((0xfffe, 0x10000)));
        // data covering BASIC's start pointer: the pointer keeps its value from before
        m.bus.ram[0x2b] = 0x01;
        m.bus.ram[0x2c] = 0x08;
        assert!(m.load_prg(&[0x2b, 0x00, 0x34, 0x12]).is_ok());
        assert_eq!(&m.bus.ram[0x2b..0x2d], &[0x01, 0x08]);
        assert_eq!(&m.bus.ram[0xac..0xae], &[0x01, 0x08]);
    }
}

/// Edge-case probes of this module, kept as
/// regression tests: dummy reads with I/O side effects, accesses in their exact cycle, line
/// changes inside one device tick, NMI take-over, PB6/PB7, the keyboard and timer outputs.
#[cfg(test)]
mod edge_probes {
    use super::*;
    use crate::{BREAK, ZERO};

    fn m(code: &[u8]) -> C64 {
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        m.bus.ram.fill(0);
        m.cpu.real_chip = true;
        m.cpu.pc = 0x1000;
        m.cpu.p &= !(ZERO | INTERRUPT);
        m.bus.write(1, 0x35);
        m.bus.write(0, 0x2f);
        m.bus.ram[0x1000..0x1000 + code.len()].copy_from_slice(code);
        m.bus.ram[0xfffa..].copy_from_slice(&[0, 0x30, 0, 0, 0, 0x20]);
        m
    }
    fn timer(b: &mut C64Bus, base: u16, latch: u16, cr: u8, mask: u8) {
        b.write(base + 4, latch as u8);
        b.write(base + 5, (latch >> 8) as u8);
        b.write(base + 13, mask);
        b.write(base + 14, cr);
    }
    fn advance_to(b: &mut C64Bus, line: u16, c: u64) {
        let goal = line as u64 * 63 + c;
        while b.clock < goal {
            b.tick(1);
        }
        assert_eq!((b.clock, b.line_cycle), (goal, c));
    }

    #[test]
    fn irq_gap() {
        // Loop identical CPU/CIA inputs while varying only the phase of a disabled VIC.
        let mut results = Vec::new();
        for old in [false, true] {
            for start in [16, 41, 50] {
                let mut s = m(&[
                    0x8d, 0x0f, 0xdc, 0x8d, 0x0e, 0xdc, 0xad, 0x0d, 0xdc, 0xea, 0xea,
                ]);
                s.bus.set_old_cias(old);
                s.bus.write(0xdc06, 5 - old as u8);
                s.bus.write(0xdc07, 0);
                s.bus.write(0xdc04, 3 - old as u8);
                s.bus.write(0xdc05, 0);
                s.bus.write(0xdc0d, 0x83);
                advance_to(&mut s.bus, 2, start);
                s.cpu.a = 0x19;
                s.step();
                s.step();
                s.step();
                assert_eq!(s.cpu.a, 0x82);
                assert_eq!(s.cpu.pc, 0x1009);
                // the line is high for a cycle during the next NOP, then low again: the
                // NOP runs to its end, the interrupt comes after it
                let mut c = s.bus.cia1.clone();
                c.cycle();
                assert!(!c.ir);
                c.cycle();
                assert!(c.ir);
                s.step();
                results.push(s.cpu.pc);
            }
        }
        assert_eq!(results, [0x100a; 6]);
    }

    #[test]
    fn missing_dummy() {
        let mut obs = Vec::new();
        for code in [
            &[0x9d, 0x0d, 0xdc],
            &[0xbd, 0xff, 0xdc],
            &[0x1e, 0x0d, 0xdc],
        ] {
            let mut s = m(code);
            s.cpu.p |= INTERRUPT;
            if code[0] == 0xbd {
                s.cpu.x = 14;
            }
            timer(&mut s.bus, 0xdc00, 2, 0x19, 0x81);
            s.bus.tick(10);
            assert!(s.bus.irq_line());
            s.step();
            s.bus.tick(2);
            obs.push((
                s.bus.peek(0xdc0d),
                s.bus.cia1.icr_mask,
                s.cpu.p & crate::CARRY,
            ));
        }
        // (the third's own read comes a cycle after its dummy read: the flags still show)
        assert_eq!(obs, [(0, 1, 0), (0, 1, 0), (0, 1, 1)]);
    }

    #[test]
    fn dummy_changes_vic_cia_irq() {
        // VIC holds IRQ during CIA acknowledge. STA $D019 clears VIC before CLI.
        let mut s = m(&[0x9d, 0x0d, 0xdc, 0x8d, 0x19, 0xd0, 0x58, 0xea, 0xea]);
        s.cpu.p |= INTERRUPT;
        s.bus.write(0xd01a, 1);
        s.bus.write(0xd012, 0);
        timer(&mut s.bus, 0xdc00, 2, 0x19, 0x81);
        s.bus.tick(10);
        s.cpu.a = 1;
        s.step();
        assert!(s.bus.irq_line()); // VIC still holding
        s.step();
        assert!(!s.bus.irq_line(), "both sources acknowledged");
        s.step();
        s.step();
        assert_eq!(s.cpu.pc, 0x1008);
    }

    #[test]
    fn page_cross() {
        let mut results = vec![];
        for (code, start) in [(&[0xbd, 0xff, 0xcf][..], 59), (&[0xb1, 0x80][..], 58)] {
            let mut s = m(code);
            s.cpu.x = 0x13;
            s.cpu.y = 0x13;
            s.bus.ram[0x80..=0x81].copy_from_slice(&[0xff, 0xcf]);
            advance_to(&mut s.bus, 10, start);
            s.step();
            results.push((s.cpu.a, s.bus.line, s.bus.line_cycle));
        }
        assert_eq!(results, [(11, 11, 1); 2]);
    }

    #[test]
    fn jmp_low() {
        let mut s = m(&[0x6c, 0x04, 0xdc]);
        timer(&mut s.bus, 0xdc00, 0x1164, 0x11, 0);
        s.bus.tick(3);
        assert_eq!(s.bus.cia1.ta, 0x1164);
        s.step();
        assert_eq!(s.cpu.pc, 0x1161);
    }

    #[test]
    fn jsr_high() {
        let mut s = m(&[]);
        timer(&mut s.bus, 0xdc00, 0x1164, 0x11, 0);
        s.bus.write(0xdc02, 0x20);
        s.bus.write(0xdc03, 0x34);
        s.bus.tick(3);
        s.cpu.pc = 0xdc02;
        s.step();
        assert_eq!(s.cpu.pc, 0x5f34);
    }

    #[test]
    fn fetch_alias() {
        let mut s = m(&[]);
        timer(&mut s.bus, 0xdc00, 0x11de, 0x11, 0);
        s.bus.write(0xdc02, 0xad);
        s.bus.write(0xdc03, 4);
        s.bus.tick(3);
        s.cpu.pc = 0xdc02;
        s.step();
        assert_eq!(s.cpu.a, 0xdb);
    }

    #[test]
    fn fetch_stall() {
        let mut s = m(&[]);
        s.bus.write(0xd011, 0x1b);
        advance_to(&mut s.bus, 51, 8);
        timer(&mut s.bus, 0xdc00, 0x14d8, 0x11, 0);
        s.bus.write(0xdc06, 0xdc);
        s.bus.write(0xdc07, 0);
        s.bus.tick(3);
        s.cpu.pc = 0xdc04;
        assert_eq!(s.bus.peek(0xdc04), 0xd8);
        s.step();
        assert_eq!(s.cpu.a, 0xaa);
    }

    #[test]
    fn sprite_then_badline() {
        let mut s = m(&[0x9d, 0x00, 0x04]);
        s.cpu.a = 1;
        s.bus.write(0xd018, 0x18);
        s.bus.write(0xd011, 0x1b);
        s.bus.write(0xd016, 8);
        s.bus.write(0xd015, 0x80);
        s.bus.write(0xd00f, 50);
        s.bus.write(0xd00e, 24);
        s.bus.ram[0x07ff] = 0x81;
        s.bus.ram[0x2040] = 0xff;
        s.bus.ram[0x2008] = 0xff;
        s.bus.collisions = true;
        advance_to(&mut s.bus, 51, 4);
        s.step();
        assert_eq!((s.bus.line_cycle, s.bus.stolen), (57, 48));
        let code = s.bus.vl.codes[0];
        advance_to(&mut s.bus, 52, 0);
        assert_eq!((code, s.bus.peek(0xd01f)), (0, 0));
    }

    #[test]
    fn sprite_disable() {
        let mut s = m(&[0x8d, 0x15, 0xd0]);
        s.bus.write(0xd015, 2);
        s.bus.write(0xd003, 100);
        advance_to(&mut s.bus, 100, 51);
        s.step(); // data phase of chip cycle 55
        s.bus.tick(10);
        assert_eq!(s.bus.stolen, 5);
    }


    #[test]
    fn timer_keyboard() {
        let mut s = m(&[]);
        s.bus.press("f5"); // PA0--PB6
        s.bus.write(0xdc0e, 2);
        s.bus.tick(5);
        assert_eq!(s.bus.read(0xdc01) & 0x40, 0);
        assert_eq!(s.bus.read(0xdc00) & 1, 0);
    }



    #[test]
    fn pb_toggle() {
        let mut observations = Vec::new();
        for base in [0xdc00, 0xdd00] {
            let mut s = m(&[]);
            timer(&mut s.bus, base, 5, 0x13, 0); // pulse, continuous
            s.bus.tick(14); // pulse from the second underflow
            assert_eq!(s.bus.peek(base + 1) & 64, 64);
            s.bus.write(base + 14, 7); // select toggle, still running
            s.bus.tick(4);
            let c = if base == 0xdc00 {
                &s.bus.cia1
            } else {
                &s.bus.cia2
            };
            observations.push((s.bus.peek(base + 1) & 64, c.pb67_toggle & 64));
        }
        assert_eq!(observations, [(64, 64); 2]);
    }

    #[test]
    fn interrupts() {
        for old in [false, true] {
            for op in [0x00, 0xea] {
                // Fall on each cycle of BRK or IRQ entry. Test flags, return, vector and extra stack frame.
                for pos in 0..7 {
                    let mut s = m(&[op, 0xea]);
                    s.bus.set_old_cias(old);
                    if op == 0xea {
                        s.bus.write(0xd01a, 1);
                        s.bus.write(0xd012, 0);
                    }
                    s.bus.ram[0x2000] = 0xea;
                    timer(&mut s.bus, 0xdd00, 10, 0x19, 0x81);
                    s.bus
                        .tick(13 + old as u64 - pos - if op == 0xea { 2 } else { 0 });
                    s.step();
                    assert_eq!(s.cpu.sp, 0xfc);
                    assert_eq!(s.bus.ram[0x1fd] & BREAK != 0, op == 0x00);
                    assert_eq!(s.bus.ram[0x1fe], if op == 0x00 { 2 } else { 1 });
                    assert_eq!(s.cpu.pc, if pos < 4 { 0x3000 } else { 0x2000 });
                    if pos >= 4 {
                        s.step();
                        assert_eq!((s.cpu.pc, s.cpu.sp), (0x3000, 0xf9));
                    }
                }
            }
            let mut s = m(&[0x28, 0xea]); // PLP pulls I clear
            s.cpu.p |= INTERRUPT;
            s.cpu.sp = 0xfe;
            s.bus.write(0xd01a, 1);
            s.bus.write(0xd012, 0);
            s.bus.tick(2);
            s.step();
            assert_eq!(s.cpu.pc, 0x1001);
            s.step();
            assert_eq!(s.cpu.pc, 0x2000);
            let mut s = m(&[0x40]); // RTI pulls I clear
            s.cpu.p |= INTERRUPT;
            s.cpu.sp = 0xfc;
            s.bus.write(0xd01a, 1);
            s.bus.write(0xd012, 0);
            s.bus.tick(2);
            s.step();
            assert_eq!(s.cpu.pc, 0x2000);
            let mut s = m(&[0xea]);
            s.bus.set_old_cias(old);
            s.bus.write(0xd01a, 1);
            s.bus.write(0xd012, 0);
            timer(&mut s.bus, 0xdd00, 5, 0x19, 0x81);
            s.bus.tick(10);
            s.step();
            assert_eq!((s.cpu.pc, s.cpu.sp), (0x3000, 0xfc));
        }
    }

    #[test]
    fn cpu_port() {
        let mut s = m(&[]);
        for drive in 0..=255 {
            for ddr in 0..=255 {
                s.bus.write(0, 255);
                s.bus.write(1, drive);
                s.bus.write(0, ddr);
                s.bus.write(1, !drive);
                let expect = (!drive & ddr) | ((0x17 | (drive & 0xc8)) & !ddr);
                assert_eq!(s.bus.peek(1), expect);
                assert_eq!(s.bus.peek(0), ddr);
                let map = &s.bus.map;
                assert!((map[13] == Page::Io) == (expect & 4 != 0 && expect & 3 != 0));
                assert!((map[13] == Page::Char) == (expect & 4 == 0 && expect & 3 != 0));
                assert!((map[10] == Page::Basic) == (expect & 3 == 3));
                assert!((map[14] == Page::Kernal) == (expect & 2 != 0));
            }
        }
    }

    fn batch(a: &mut Cia, n: u64) {
        let mut left = n;
        while left > 0 {
            let mut b = a.clone();
            let mut expect = (left, 0);
            for i in 1..=left {
                let ev = b.cycle();
                if ev != 0 {
                    expect = (i, ev);
                    break;
                }
            }
            assert_eq!(a.tick(left), expect);
            macro_rules! field { ($($f:ident),*)=> { $(assert_eq!(a.$f,b.$f,stringify!($f));)* }; }
            field!(pra, prb, ddra, ddrb, ta, tb, ta_latch, tb_latch, cra, crb, icr_mask, icr_data, ir, old, pin_low, icr_read, delay, feed, pb67_out, pb67_toggle, icr_new, icr_ack, icr_stages, tb_lost, shifter, half_bits, sdr_full, cnt_out, sdr_stages, sdr_busy, sdr_finish);
            left -= expect.0;
        }
    }

    #[test]
    fn check_fast() {
        let mut seed = 0x556611223344u64;
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for old in [false, true] {
            let mut a = Cia::new();
            a.old = old;
            for l in [0u16, 1, 2, 3, 7, 0xffff] {
                for mode in [0, 0x20, 0x40, 0x60] {
                    for cr in [0, 1, 3, 7, 9, 0x11, 0x19, 0x1b, 0x1f] {
                        a.write(4, l as u8);
                        a.write(5, (l >> 8) as u8);
                        a.write(6, l as u8);
                        a.write(7, (l >> 8) as u8);
                        a.write(13, 0x83);
                        a.write(14, cr);
                        a.write(15, cr | mode);
                        batch(&mut a, 65542);
                        a.read(13, 255, 255);
                        batch(&mut a, 120);
                    }
                }
            }
            for _ in 0..100_000 {
                let r = rand();
                let reg = [4, 5, 6, 7, 13, 14, 15, 13][(r & 7) as usize];
                let val = if r & 16 == 0 {
                    (r >> 7) as u8
                } else if reg == 5 || reg == 7 {
                    0
                } else {
                    (r >> 7) as u8 & 3
                };
                if reg == 13 && r & 8 == 0 {
                    a.read(13, 255, 255);
                } else {
                    a.write(reg, val);
                }
                batch(&mut a, rand() % 65);
            }
        }
    }


    #[test]
    fn dummy_rts() {
        let mut s = m(&[0x60]);
        s.cpu.p |= INTERRUPT;
        s.cpu.sp = 0xfd;
        s.bus.ram[0x1fe..0x200].copy_from_slice(&[0x0d, 0xdc]);
        timer(&mut s.bus, 0xdc00, 2, 0x19, 0x81);
        s.bus.tick(10);
        s.step();
        assert_eq!(s.cpu.pc, 0xdc0e);
        s.bus.tick(2);
        assert_eq!(s.bus.peek(0xdc0d), 0);
    }

    #[test]
    fn combined_sources_normal() {
        for old in [false, true] {
            for vic_first in [false, true] {
                let code = if vic_first {
                    [0x8d, 0x19, 0xd0, 0xad, 0x0d, 0xdc]
                } else {
                    [0xad, 0x0d, 0xdc, 0x8d, 0x19, 0xd0]
                };
                let mut s = m(&code);
                s.cpu.p |= INTERRUPT;
                s.cpu.a = 1;
                s.bus.set_old_cias(old);
                s.bus.write(0xd01a, 1);
                s.bus.write(0xd012, 0);
                timer(&mut s.bus, 0xdc00, 2, 0x19, 0x81);
                s.bus.tick(10);
                let first = s.bus.irq_at;
                assert!(s.bus.irq_line());
                s.step();
                assert!(s.bus.irq_line());
                assert_eq!(s.bus.irq_at, first);
                s.step();
                assert!(!s.bus.irq_line());
                assert_eq!(s.bus.irq_was, (first, s.bus.clock));
            }
        }
    }

    #[test]
    fn mode_b_counts() {
        for mode in [0x40, 0x60] {
            let mut s = m(&[]);
            let b = &mut s.bus;
            b.write(0xdc06, 2);
            b.write(0xdc07, 0);
            b.write(0xdc0f, mode | 0x17);
            timer(b, 0xdc00, 9, 0x11, 0x82);
            let mut ta = vec![];
            let mut tb = vec![];
            for i in 1..=100 {
                b.tick(1);
                if b.cia1.delay & LOAD_A2 != 0 && i > 2 {
                    ta.push(i);
                }
                if b.cia1.delay & LOAD_B2 != 0 && i > 2 {
                    tb.push(i);
                }
            }
            assert_eq!(ta, vec![12, 22, 32, 42, 52, 62, 72, 82, 92]);
            assert_eq!(tb, vec![33, 63, 93]);
        }
    }

    #[test]
    fn branch_operand() {
        let mut s = m(&[]);
        s.cpu.p |= ZERO;
        s.bus.write(0xd01d, 0xd0); // BNE not taken
        s.bus.coll_ss = 3; // latched until the CPU reads the displacement
        s.cpu.pc = 0xd01d;
        s.step();
        assert_eq!(s.cpu.pc, 0xd01f);
        assert_eq!(s.bus.peek(0xd01e), 0);
    }

    #[test]
    fn irq_fetch() {
        let mut s = m(&[0x4c, 0x0d, 0xdc]); // First discarded opcode fetch of IRQ is at $DC0D
        timer(&mut s.bus, 0xdc00, 2, 0x19, 0x81);
        s.bus.tick(10);
        s.step();
        assert_eq!(s.cpu.pc, 0x2000);
        assert_eq!(s.bus.peek(0xdc0d), 0);
    }

    /// A badline begun by a $D011 write in BASIC ROM's last bytes: the three $FF characters
    /// take their colour from the RAM under the ROM at the CPU's next opcode, as in VICE
    /// (`tests/data/vice/latecol`), not from the ROM byte the CPU reads.
    #[test]
    fn late_badline_colour_comes_from_the_ram_at_the_next_opcode() {
        let mut s = m(&[]);
        s.bus.roms = Roms::new(&[0; 8192], &[0xea; 8192], &[0; 4096]).unwrap();
        s.bus.write(1, 0x37);
        s.bus.ram[0x9ffd..=0xa000].copy_from_slice(&[0x8d, 0x11, 0xd0, 7]);
        s.cpu.pc = 0x9ffd;
        s.cpu.a = 0x1c;
        s.bus.write(0xd011, 0x1b);
        advance_to(&mut s.bus, 52, 17);
        s.step();
        s.step(); // the next opcode fetch waits for the VIC
        assert_eq!(s.bus.vl.codes[7..10], [0xff; 3]);
        assert_eq!(s.bus.vl.colors[7..10], [7; 3]);
    }

    /// A CIA line that is low, an ICR read, and a new interrupt in the same cycle: the line
    /// stays low, so there is no new NMI edge (a line that was high gives one).
    #[test]
    fn a_line_kept_low_through_an_icr_read_makes_no_new_edge() {
        for old in [false, true] {
            let mut c = Cia::new();
            c.old = old;
            c.write(4, 3);
            c.write(5, 0);
            c.write(0xd, 0x81);
            c.write(0xe, 0x11);
            while c.tick(1).1 & LINE_EDGE == 0 {}
            assert!(c.ir);
            while c.delay & INT1 == 0 {
                assert_eq!(c.cycle() & LINE_EDGE, 0);
            }
            c.read(0xd, 0xff, 0xff);
            let ev = c.cycle();
            assert_eq!((ev & LINE_LOW, ev & LINE_EDGE, c.ir), (LINE_LOW, 0, true), "old {old}");
        }
    }
}

/// What VICE's test bench asks beyond the tests above (its own programs are not in here:
/// each of these is a small case of one, whose answer x64sc and the bench agree on).
#[cfg(test)]
mod bench {
    use super::*;

    fn bus() -> C64Bus {
        let mut b = C64Bus::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        b.ram.fill(0);
        b
    }

    /// Run to cycle `cycle` of raster line `line`, going round the frame if it is over.
    fn beam(b: &mut C64Bus, line: u16, cycle: u64) {
        b.tick(1);
        while (b.line, b.line_cycle) != (line, cycle) {
            b.tick(1);
        }
    }

    /// A machine with a program at $1000 and RAM under the ROMs, IRQs allowed.
    fn machine(program: &[u8]) -> C64 {
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        m.bus.ram.fill(0);
        m.bus.write(0x0001, 0x35);
        m.bus.write(0x0000, 0x2f);
        m.bus.ram[0x1000..0x1000 + program.len()].copy_from_slice(program);
        m.cpu.pc = 0x1000;
        m.cpu.p &= !INTERRUPT;
        m.cpu.real_chip = true;
        m
    }

    /// The underflows of timer A before each ICR bit 3, with `bytes` written to the serial port.
    fn serial(cra: u8, bytes: &[u8]) -> Vec<usize> {
        let mut c = Cia::new();
        c.write(4, 9);
        c.write(5, 0);
        c.write(0xe, cra);
        let (mut underflows, mut done) = (0, Vec::new());
        for t in 0..600 {
            if t % 20 == 0 {
                if let Some(&v) = bytes.get(t / 20) {
                    c.write(0xc, v);
                }
            }
            c.cycle();
            underflows += (c.icr_data & 1) as usize;
            if c.icr_data & 8 != 0 {
                done.push(underflows);
            }
            c.icr_data = 0;
        }
        done
    }

    #[test]
    fn the_serial_port_sends_a_byte_in_16_underflows_of_timer_a() {
        assert_eq!(serial(0x51, &[]), [0usize; 0], "nothing to send");
        assert_eq!(serial(0x11, &[0x5a]), [0usize; 0], "an input without a clock");
        // the flag comes when one of the 16 half bits is left
        assert_eq!(serial(0x51, &[0x5a]), [15]);
        let two = serial(0x51, &[0x5a, 0xa5]);
        assert_eq!(two.len(), 2);
        assert_eq!(two[1] - two[0], 16, "the second byte follows without a gap");
    }

    #[test]
    fn a_second_icr_read_in_the_next_cycle_still_sees_the_flags_of_an_8521() {
        for (old, again) in [(false, 0x81), (true, 0x80)] {
            let mut c = Cia::new();
            c.old = old;
            c.write(0xd, 0x81);
            c.write(4, 9);
            c.write(5, 0);
            c.write(0xe, 0x19);
            c.tick(100);
            while !c.ir {
                c.cycle();
            }
            c.cycle();
            assert_eq!(c.read(0xd, 0xff, 0xff), 0x81);
            c.cycle();
            assert_eq!(c.read(0xd, 0xff, 0xff), again, "old {old}");
            c.cycle();
            c.cycle();
            assert_eq!(c.read(0xd, 0xff, 0xff), 0, "old {old}");
        }
    }

    #[test]
    fn a_6526_loses_timer_bs_flag_when_the_icr_was_just_read() {
        // reads of the ICR in every cycle around the underflow: how often is the flag seen?
        let seen = |old: bool, read_at: u64| {
            let mut c = Cia::new();
            c.old = old;
            c.write(6, 9);
            c.write(7, 0);
            c.write(0xf, 0x19);
            let mut seen = false;
            for t in 0..30 {
                if t == read_at {
                    seen |= c.read(0xd, 0xff, 0xff) & 2 != 0;
                }
                c.cycle();
            }
            seen | (c.read(0xd, 0xff, 0xff) & 2 != 0)
        };
        assert_eq!((0..25).filter(|&t| !seen(false, t)).count(), 0);
        assert_eq!((0..25).filter(|&t| !seen(true, t)).count(), 1);
    }

    #[test]
    fn a_stalled_sei_holds_back_an_irq_but_not_an_nmi() {
        // SEI's second cycle waits for a badline; the line falls while it waits
        let handler = |nmi: bool| {
            let mut m = machine(&[0x78, 0xea, 0xea, 0xea]);
            m.bus.ram[0xfffa..=0xffff].copy_from_slice(&[0x00, 0x30, 0, 0, 0x00, 0x20]);
            m.bus.ram[0x2000] = 0xea;
            m.bus.ram[0x3000] = 0xea;
            m.bus.write(0xd011, 0x1b);
            beam(&mut m.bus, 0x33, 10); // the last cycle in which the CPU may read
            let cia = if nmi { 0xdd00 } else { 0xdc00 };
            m.bus.write(cia + 0xd, 0x81);
            m.bus.write(cia + 4, 10);
            m.bus.write(cia + 5, 0);
            m.bus.write(cia + 0xe, 0x19);
            let from = m.bus.clock;
            m.step();
            assert!(m.bus.clock - from > 20, "it did wait");
            m.cpu.pc
        };
        assert_eq!(handler(false), 0x1001);
        assert_eq!(handler(true), 0x3000, "at once, not after the next instruction");
    }

    #[test]
    fn a_collision_interrupts_in_the_cycle_that_draws_it() {
        let entered = |x: u8, program: &[u8]| {
            let mut m = machine(&[]);
            for k in 0..0x800 {
                m.bus.ram[0x1000 + k] = program[k % program.len()];
            }
            m.bus.ram[0xfffe..=0xffff].copy_from_slice(&[0x00, 0x20]);
            m.bus.write(0xd011, 0x0b); // no badlines
            m.bus.write(0xd018, 0x14);
            m.bus.write(0xd015, 3);
            for n in 0..2 {
                m.bus.write(0xd000 + 2 * n, x);
                m.bus.write(0xd001 + 2 * n, 100);
                m.bus.ram[0x07f8 + n as usize] = 0xc0;
            }
            m.bus.ram[0x3000..0x3040].fill(0xff);
            m.bus.collisions = true;
            beam(&mut m.bus, 101, 0);
            m.bus.write(0xd019, 0xff);
            m.bus.write(0xd01a, 4);
            while m.cpu.pc & 0xff00 != 0x2000 {
                m.step();
            }
            assert_eq!(m.bus.line, 101);
            m.bus.line_cycle
        };
        let (left, right) = (entered(40, &[0xea]), entered(200, &[0xea]));
        assert!((20..34).contains(&left), "{left}");
        assert!((right - left).abs_diff(20) <= 2, "160 pixels are 20 cycles: {left} {right}");
        // INC $4000,X: the drawing cycle wanders through the instruction's seven
        let all: Vec<u64> = (0..8).map(|k| entered(40 + 8 * k, &[0xfe, 0x00, 0x40])).collect();
        assert_eq!(all, [28, 35, 35, 35, 35, 35, 35, 35]);
    }

    /// Pull the light pen's line through CIA 1's port B at `line`, `cycle`; back up at once.
    fn pen_at(b: &mut C64Bus, line: u16, cycle: u64) -> (u8, u8, u8) {
        beam(b, line, cycle);
        b.write(0xdc03, 0x10);
        b.write(0xdc01, 0x00);
        b.tick(1);
        b.write(0xdc01, 0x10);
        (b.read(0xd013), b.read(0xd014), b.peek(0xd019) & 8)
    }

    #[test]
    fn the_light_pen_latches_the_beam_once_a_frame() {
        let mut b = bus();
        let (x, y, irq) = pen_at(&mut b, 100, 29);
        assert_eq!((y, irq), (100, 8));
        b.write(0xd019, 8);
        assert_eq!(pen_at(&mut b, 120, 40), (x, y, 0), "a second time in this frame: nothing");
        let (x2, y2, irq) = pen_at(&mut b, 90, 39); // the next frame
        assert_eq!((x2, y2, irq), (x + 40, 90, 8), "10 cycles are 80 pixels, 40 units of 2");
        b.write(0xd019, 8);
        assert_eq!(pen_at(&mut b, 311, 30), (x2, y2, 0), "already used in that frame");
        assert_eq!(pen_at(&mut b, 311, 30), (x2, y2, 0), "nothing is latched in the last line");
    }

    #[test]
    fn a_light_pen_held_low_triggers_at_the_start_of_every_frame() {
        let mut b = bus();
        beam(&mut b, 200, 10);
        b.write(0xdc03, 0x10);
        b.write(0xdc01, 0x00);
        b.write(0xd019, 8);
        beam(&mut b, 0, 5);
        assert_eq!((b.read(0xd013), b.read(0xd014), b.peek(0xd019) & 8), (0xd1, 0, 8));
        b.write(0xdc01, 0x10);
        b.write(0xd019, 8);
        beam(&mut b, 0, 5);
        assert_eq!(b.peek(0xd019) & 8, 0, "released, it does not");
    }

    /// STX/STA-like unstable stores and ANE, started so many cycles into a badline.
    fn unstable(program: &[u8], at: Option<u64>) -> C64 {
        let mut m = machine(program);
        m.bus.write(0xd011, 0x1b);
        beam(&mut m.bus, 0x33, 0);
        match at {
            Some(c) => beam(&mut m.bus, 0x3b, c),
            None => beam(&mut m.bus, 0x3d, 1),
        }
        m
    }

    #[test]
    fn shx_loses_its_and_when_the_vic_stops_it_in_the_dummy_read() {
        // SHX $2000,Y with X = $FF: $21, or $FF if the read before the write had to wait
        let stored = |at| {
            let mut m = unstable(&[0x9e, 0x00, 0x20], at);
            (m.cpu.x, m.cpu.y) = (0xff, 5);
            m.step();
            m.bus.ram[0x2005]
        };
        assert_eq!(stored(None), 0x21);
        let all: Vec<u8> = (0..11).map(|c| stored(Some(c))).collect();
        assert_eq!(all.iter().filter(|&&v| v == 0xff).count(), 1, "{all:x?}");
        assert_eq!(all.iter().filter(|&&v| v == 0x21).count(), 10, "{all:x?}");
    }

    #[test]
    fn anes_constant_is_ef_and_ee_when_the_vic_stops_it() {
        let result = |at| {
            let mut m = unstable(&[0x8b, 0xff], at);
            (m.cpu.a, m.cpu.x) = (0, 0xff);
            m.step();
            m.cpu.a
        };
        assert_eq!(result(None), 0xef);
        let all: Vec<u8> = (0..11).map(|c| result(Some(c))).collect();
        assert_eq!(all.iter().filter(|&&v| v == 0xee).count(), 1, "{all:x?}");
        assert_eq!(all.iter().filter(|&&v| v == 0xef).count(), 10, "{all:x?}");
    }

    #[test]
    fn a_d011_write_in_a_lines_last_cycle_counts_for_the_next_line() {
        // line $33 is a badline with YSCROLL 3. Written in its last cycle, YSCROLL 4 does
        // not touch it, but makes line $34 one
        let mut b = bus();
        b.write(0xd011, 0x1b);
        beam(&mut b, 0, 5);
        beam(&mut b, 0x33, 62);
        let (row, stolen) = (b.vl.badline, b.stolen);
        b.write(0xd011, 0x1c);
        assert_eq!((row, b.vl.badline), (true, true));
        b.tick(1);
        assert_eq!((b.line, b.vl.badline), (0x34, true));
        b.tick(62);
        assert!(b.stolen > stolen);
    }

    #[test]
    fn a_compare_with_line_0_written_in_the_last_cycle_of_the_frame_matches() {
        let mut b = bus();
        b.write(0xd011, 0x1b);
        b.write(0xd012, 100);
        beam(&mut b, 311, 62);
        b.write(0xd019, 1);
        b.write(0xd012, 0);
        b.write(0xd011, 0x1b);
        b.tick(3);
        assert_eq!(b.peek(0xd019) & 1, 1);
    }

    #[test]
    fn a_sprite_started_again_in_its_last_line_goes_on_without_a_gap() {
        let mut m = machine(&[0xce, 0x01, 0xd0]); // DEC $D001
        m.bus.write(0xd011, 0x1b);
        m.bus.write(0xd018, 0x14);
        m.bus.write(0xd015, 1);
        m.bus.write(0xd000, 200);
        m.bus.write(0xd001, 100);
        m.bus.write(0xd027, 1);
        m.bus.ram[0x07f8] = 0xc0;
        m.bus.ram[0x3000..0x3040].fill(0xff);
        beam(&mut m.bus, 0, 0);
        beam(&mut m.bus, 121, 20); // its data have ended, its last line is on the screen
        m.bus.write(0xd001, 121);
        beam(&mut m.bus, 121, 50);
        m.step(); // the DMA begins again in cycle 54; from 56 on Y is 120: matches no more
        assert_eq!((m.bus.line, m.bus.line_cycle, m.bus.peek(0xd001)), (121, 56, 120));
        beam(&mut m.bus, 200, 0);
        m.bus.draw();
        let row = |r: usize| (r - FIRST_LINE as usize) * PIC_W + 208;
        let lit: Vec<usize> = (60..190).filter(|&r| m.bus.picture()[row(r)] == 1).collect();
        assert_eq!(lit, (101..143).collect::<Vec<_>>());
    }

    #[test]
    fn a_sprite_fetch_without_dma_gets_the_byte_of_the_cpus_vic_access() {
        let mut b = bus();
        b.ram[0x3fff] = 0x3c;
        beam(&mut b, 100, 57 + 2 * 2); // sprite 2's first cycle
        b.write(0xd020, 0x5a);
        b.tick(1);
        assert_eq!(b.vl.s_bus[4], 0x5a);
        beam(&mut b, 101, 20);
        assert_eq!(b.vl.next[2], [0x5a, 0x3c, 0xff]);
        assert_eq!(b.vl.next[1], [0xff, 0x3c, 0xff]);
    }

    #[test]
    fn a_machine_begins_with_its_cartridge() {
        let crt = |start: u16, rom: &[u8]| {
            let mut f = b"C64 CARTRIDGE   \0\0\0\x40\x01\0\0\0\0\0".to_vec();
            f.resize(0x40, 0);
            f.extend(b"CHIP\0\0\x20\x10\0\0\0\0");
            f.extend([(start >> 8) as u8, 0, 0x20, 0]);
            f.extend(rom);
            Cart::from_crt(&f).unwrap()
        };
        let mut rom = vec![0xea; 0x2000];
        rom[..5].copy_from_slice(&[0xa9, 0x42, 0x8d, 0x00, 0x04]); // LDA #$42, STA $0400
        rom[0x1ffc..0x1ffe].copy_from_slice(&[0x00, 0xe0]);
        let mut m = C64::new(Roms::new(&[1; 8192], &[2; 8192], &[3; 4096]).unwrap());
        m.set_cart(crt(0xe000, &rom));
        assert_eq!(m.cpu.pc, 0xe000);
        m.step();
        m.step();
        assert_eq!(m.bus.ram[0x0400], 0x42);
        // an 8K cartridge: BASIC stays, writes go into the RAM below, bank bits switch it off
        let mut m = C64::new(Roms::new(&[1; 8192], &[2; 8192], &[3; 4096]).unwrap());
        m.bus.ram.fill(0);
        m.set_cart(crt(0x8000, &[7; 0x2000]));
        m.bus.write(0x0000, 0x2f);
        m.bus.write(0x0001, 0x37);
        m.bus.write(0x8000, 9);
        let at = |m: &C64| [0x8000, 0xa000, 0xe000].map(|a| m.bus.peek(a));
        let kernal = at(&m)[2];
        let basic = at(&m)[1];
        assert_eq!((at(&m)[0], m.bus.ram[0x8000]), (7, 9));
        assert!(basic != 0 && kernal != 0);
        m.bus.write(0x0001, 0x36);
        assert_eq!(at(&m), [9, 0, kernal]);
        m.bus.write(0x0001, 0x37);
        m.bus.set_cart(None);
        assert_eq!(at(&m), [9, basic, kernal]);
    }

    fn american(video: Video) -> C64Bus {
        let mut b = bus();
        b.set_video(video).unwrap();
        b
    }

    #[test]
    fn each_machine_has_its_own_frame_and_mains() {
        for (video, frame) in [(Video::Pal, 312 * 63), (Video::OldNtsc, 262 * 64), (Video::Ntsc, 263 * 65)] {
            let mut b = american(video);
            beam(&mut b, 100, 5);
            let from = b.clock;
            beam(&mut b, 100, 5);
            assert_eq!(b.clock - from, frame, "{video:?}");
            // the clock is right when bit 7 of CRA names the mains it hangs on
            for (cra, tenths) in [(0x80 * (video == Video::Pal) as u8, 20), (0x80 * (video != Video::Pal) as u8, if video == Video::Pal { 16 } else { 24 })] {
                b.write(0xdc0e, cra);
                for r in [0xdc0b, 0xdc0a, 0xdc09, 0xdc08] {
                    b.write(r, 0);
                }
                b.tick(2 * video.clock_hz());
                b.read(0xdc0b);
                let (s, t) = (b.read(0xdc09), b.read(0xdc08));
                let got = 10 * s + t;
                assert!((tenths - 1..=tenths + 1).contains(&got), "{video:?}, CRA ${cra:02x}: {got} tenths of a second");
            }
        }
        let mut b = bus();
        b.tick(100_000);
        assert!(b.set_video(Video::Ntsc).is_err(), "not in a running machine");
    }

    #[test]
    fn a_sprite_crosses_the_end_of_an_american_frame() {
        let mut b = american(Video::Ntsc);
        for (r, v) in [(0x15, 7), (0, 200), (1, 250), (2, 230), (3, 250), (4, 255), (5, 250), (0x27, 1), (0x28, 1), (0x29, 1)] {
            b.write(0xd000 + r, v);
        }
        b.write(0xd018, 0x14);
        b.ram[0x07f8..0x07fb].fill(0xc0);
        b.ram[0x3000..0x3040].fill(0xff);
        for _ in 0..3 {
            beam(&mut b, 100, 0);
            b.write(0xd011, 0x1b);
            beam(&mut b, 249, 10); // the trick that leaves the lower border open
            b.write(0xd011, 0x13);
        }
        beam(&mut b, 20, 0);
        b.draw();
        assert_eq!(b.picture().len(), PIC_W * 247);
        for x in [210, 240, 264] {
            let lit: Vec<usize> = (0..247).filter(|r| b.picture()[r * PIC_W + x + 8] == 1).collect();
            assert_eq!(lit, (251 - 28..251 - 28 + 21).collect::<Vec<_>>(), "x {x}: without a gap at line 0");
        }
    }

    #[test]
    fn only_the_newer_vic_shows_a_grey_dot() {
        for (old, dots) in [(false, 1), (true, 0)] {
            let mut b = bus();
            b.set_old_vic(old);
            b.write(0xd011, 0);
            b.write(0xd020, 1);
            beam(&mut b, 100, 30);
            b.write(0xd020, 2);
            beam(&mut b, 200, 0);
            b.draw();
            let row = &b.picture()[(100 - FIRST_LINE as usize) * PIC_W..][..PIC_W];
            assert_eq!(row.iter().filter(|&&p| p == 15).count(), dots, "old {old}");
            assert!(row[0] == 1 && row[PIC_W - 1] == 2);
        }
    }
}
