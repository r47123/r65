//! The SID as far as a program and a test can see it without sound: the registers, the
//! three envelope generators (so $D41C reads voice 3's envelope as on the chip, and
//! whether a voice is sounding can be judged), the three oscillators with their waveform
//! output (so $D41B reads voice 3's, the noise random numbers included), the data bus
//! (a read of a write-only register gives the last value until it fades), as the 8580
//! (VICE's default) or the 6581.
//!
//! The envelope generator behaves as reSID 1.0's (Dag Lem's, from sampling ENV3 on real
//! chips and from the die), cycle by cycle, which is what VICE 3.10 runs when its SID is
//! clocked a cycle at a time (every sampling method but "fast", which never updates
//! $D41C): a 15-bit rate counter that wraps at $8000 when its period is lowered below it
//! (the "ADSR delay bug"), the exponential divider (1, 2, 4, 8, 16, 30 below $FF, $5D,
//! $36, $1A, $0E, $06), the hold at zero, and the one to three cycles the chip takes to
//! change state after a gate write. Pinned against VICE in tests/vice_timing.rs.
//!
//! Written in this crate's own code after reading reSID's envelope.h/envelope.cc (GPL-2.0
//! or later, VICE's copy): the logic follows it closely, so this module is GPL-2.0-or-later
//! too (see NOTICE).
//!
//! Time is lazy: the envelopes are brought up to a cycle when a SID register is read or
//! written and when someone asks (`sync`). Between their events they jump.
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

/// Rate counter periods for the 16 attack/decay/release values (reSID's measurements).
const PERIOD: [u16; 16] = [8, 31, 62, 94, 148, 219, 266, 312, 391, 976, 1953, 3125, 3906, 11719, 19531, 31250];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Attack,
    DecaySustain,
    Release,
}

crate::state::walk_enum!(State { Attack, DecaySustain, Release });

#[derive(Clone, Debug)]
pub struct Envelope {
    rate_counter: u16,
    rate_period: u16,
    exp_counter: u32,
    exp_period: u32,
    /// The envelope level (what the DAC gets).
    pub counter: u8,
    /// What $D41C shows: the level at the start of the cycle.
    env3: u8,
    // pipeline delays, in cycles left
    env_pipe: u8,
    exp_pipe: u8,
    state_pipe: u8,
    hold_zero: bool,
    reset_rate: bool,
    attack: u8,
    decay: u8,
    sustain: u8,
    release: u8,
    gate: bool,
    state: State,
    next: State,
    /// The level was above zero at some cycle since `Sid::listen` last looked.
    was_up: bool,
}

crate::state::walk_fields!(Envelope {
    rate_counter, rate_period, exp_counter, exp_period, counter, env3, env_pipe, exp_pipe, state_pipe,
    hold_zero, reset_rate, attack, decay, sustain, release, gate, state, next,
} tools {
    was_up,
});

impl Default for Envelope {
    /// Power-on: the counter's odd bits are high, release state with release 0.
    fn default() -> Self {
        Envelope {
            rate_counter: 0,
            rate_period: PERIOD[0],
            exp_counter: 0,
            exp_period: 1,
            counter: 0xaa,
            env3: 0,
            env_pipe: 0,
            exp_pipe: 0,
            state_pipe: 0,
            hold_zero: false,
            reset_rate: false,
            attack: 0,
            decay: 0,
            sustain: 0,
            release: 0,
            gate: false,
            state: State::Release,
            next: State::Release,
            was_up: false,
        }
    }
}

impl Envelope {
    /// The divider for decay and release, from the level just reached.
    fn exp_period_from_level(&mut self) {
        self.exp_period = match self.counter {
            0xff => 1,
            0x5d => 2,
            0x36 => 4,
            0x1a => 8,
            0x0e => 16,
            0x06 => 30,
            0x00 => {
                self.hold_zero = true; // at zero the counter stops
                1
            }
            _ => return,
        };
    }

    fn state_change(&mut self) {
        self.state_pipe -= 1;
        match self.next {
            State::Attack if self.state_pipe == 0 => {
                self.state = State::Attack;
                self.rate_period = PERIOD[self.attack as usize];
                self.hold_zero = false;
            }
            State::Release
                if (self.state == State::Attack && self.state_pipe == 0)
                    || (self.state == State::DecaySustain && self.state_pipe == 1) =>
            {
                self.state = State::Release;
                self.rate_period = PERIOD[self.release as usize];
            }
            _ => {}
        }
    }

    /// One cycle.
    fn step(&mut self) {
        self.env3 = self.counter;
        if self.state_pipe > 0 {
            self.state_change();
        }
        if self.env_pipe > 0 {
            self.env_pipe -= 1;
            if self.env_pipe == 0 && !self.hold_zero {
                match self.state {
                    State::Attack => {
                        self.counter = self.counter.wrapping_add(1);
                        if self.counter == 0xff {
                            self.state = State::DecaySustain;
                            self.rate_period = PERIOD[self.decay as usize];
                        }
                    }
                    State::DecaySustain | State::Release => self.counter = self.counter.wrapping_sub(1),
                }
                self.exp_period_from_level();
            }
        }
        let exp_due = self.exp_pipe > 0 && {
            self.exp_pipe -= 1;
            self.exp_pipe == 0
        };
        if exp_due {
            self.exp_counter = 0;
            let at_sustain = self.counter == self.sustain * 0x11;
            if (self.state == State::DecaySustain && !at_sustain) || self.state == State::Release {
                self.env_pipe = 1;
            }
        } else if self.reset_rate {
            self.rate_counter = 0;
            self.reset_rate = false;
            if self.state == State::Attack {
                self.exp_counter = 0;
                self.env_pipe = 2;
            } else if !self.hold_zero {
                self.exp_counter += 1;
                if self.exp_counter == self.exp_period {
                    self.exp_pipe = if self.exp_period != 1 { 2 } else { 1 };
                }
            }
        }
        if self.rate_counter != self.rate_period {
            self.rate_counter += 1;
            if self.rate_counter & 0x8000 != 0 {
                self.rate_counter = (self.rate_counter + 1) & 0x7fff;
            }
        } else {
            self.reset_rate = true;
        }
    }

    /// `n` cycles: one by one around events, in jumps while only the rate counter counts.
    pub fn clock(&mut self, mut n: u64) {
        while n > 0 {
            let quiet = self.state_pipe == 0 && self.env_pipe == 0 && self.exp_pipe == 0 && !self.reset_rate;
            // cycles until the rate counter equals its period
            let (rc, p) = (self.rate_counter as u64, self.rate_period as u64);
            let d = if rc <= p { p - rc } else { 0x7fff - rc + p };
            if !quiet || d == 0 {
                self.step();
                self.was_up |= self.counter > 0;
                n -= 1;
                continue;
            }
            let m = n.min(d);
            self.rate_counter = if rc <= p || m <= 0x7fff - rc { rc + m } else { m - (0x7fff - rc) } as u16;
            self.env3 = self.counter;
            n -= m;
        }
    }

    fn write_control(&mut self, v: u8) {
        let gate = v & 1 != 0;
        if gate == self.gate {
            return;
        }
        if gate {
            // the decay rate is active for the attack's first cycle
            self.next = State::Attack;
            self.state = State::DecaySustain;
            self.rate_period = PERIOD[self.decay as usize];
            self.state_pipe = 2;
            if self.reset_rate || self.exp_pipe == 2 {
                self.env_pipe = if self.exp_period == 1 || self.exp_pipe == 2 { 2 } else { 4 };
            } else if self.exp_pipe == 1 {
                self.state_pipe = 3;
            }
        } else {
            self.next = State::Release;
            self.state_pipe = if self.env_pipe > 0 { 3 } else { 2 };
        }
        self.gate = gate;
    }

    fn write_attack_decay(&mut self, v: u8) {
        self.attack = v >> 4;
        self.decay = v & 15;
        match self.state {
            State::Attack => self.rate_period = PERIOD[self.attack as usize],
            State::DecaySustain => self.rate_period = PERIOD[self.decay as usize],
            State::Release => {}
        }
    }

    fn write_sustain_release(&mut self, v: u8) {
        self.sustain = v >> 4;
        self.release = v & 15;
        if self.state == State::Release {
            self.rate_period = PERIOD[self.release as usize];
        }
    }
}

/// Which SID: the 8580 of the C64C (VICE's default) or the 6581 of the older boards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Model {
    Mos6581,
    #[default]
    Mos8580,
}

crate::state::walk_enum!(Model { Mos6581, Mos8580 });

impl Model {
    /// Cycles the test bit takes to fill the noise shift register with ones (start, per bit).
    fn shift_reset(self) -> (i64, i64) {
        match self {
            Model::Mos6581 => (35_000, 1_000),
            Model::Mos8580 => (2_519_864, 315_000),
        }
    }
    /// Cycles a waveform output keeps floating after the waveform is switched off (start, per bit).
    fn floating(self) -> (i64, i64) {
        match self {
            Model::Mos6581 => (182_000, 1_500),
            Model::Mos8580 => (4_400_000, 50_000),
        }
    }
    /// Cycles the data bus keeps the last value written or read.
    fn bus_ttl(self) -> u64 {
        match self {
            Model::Mos6581 => 0x1d00,
            Model::Mos8580 => 0xa2000,
        }
    }
}

/// One voice's oscillator and waveform selector (12-bit output; $D41B shows voice 3's
/// upper 8 bits).
#[derive(Clone, Debug)]
pub struct Osc {
    acc: u32,
    freq: u32,
    pw: u32,
    shift: u32,
    shift_pipe: u8,
    shift_reset: i64,
    /// The pulse comparison of the cycle before (0 or $FFF).
    pulse: u32,
    waveform: u8,
    test: bool,
    sync: bool,
    ring_msb_mask: u32,
    no_noise: u32,
    noise_out: u32,
    no_pulse: u32,
    /// The waveform output (12 bits) and what OSC3 latches.
    pub out: u32,
    osc3: u32,
    tri_saw_pipe: u32,
    floating_ttl: i64,
    msb_rising: bool,
}

crate::state::walk_fields!(Osc {
    acc, freq, pw, shift, shift_pipe, shift_reset, pulse, waveform, test, sync, ring_msb_mask, no_noise,
    noise_out, no_pulse, out, osc3, tri_saw_pipe, floating_ttl, msb_rising,
});

impl Default for Osc {
    /// Power-on.
    fn default() -> Self {
        let mut o = Osc {
            acc: 0x555555,
            freq: 0,
            pw: 0,
            shift: 0x7ffffe,
            shift_pipe: 0,
            shift_reset: 0,
            pulse: 0xfff,
            waveform: 0,
            test: false,
            sync: false,
            ring_msb_mask: 0,
            no_noise: 0xfff,
            noise_out: 0,
            no_pulse: 0xfff,
            out: 0,
            osc3: 0,
            tri_saw_pipe: 0x555,
            floating_ttl: 0,
            msb_rising: false,
        };
        o.set_noise_output();
        o
    }
}

/// reSID's samples of the combined waveforms (`src/resid/README.md`), by chip and
/// waveform bits 3, 5, 6, 7 (sawtooth+triangle, pulse+triangle, pulse+sawtooth, all three).
static COMBINED: [[&[u8; 4096]; 4]; 2] = [
    [
        include_bytes!("resid/wave6581__ST.dat"),
        include_bytes!("resid/wave6581_P_T.dat"),
        include_bytes!("resid/wave6581_PS_.dat"),
        include_bytes!("resid/wave6581_PST.dat"),
    ],
    [
        include_bytes!("resid/wave8580__ST.dat"),
        include_bytes!("resid/wave8580_P_T.dat"),
        include_bytes!("resid/wave8580_PS_.dat"),
        include_bytes!("resid/wave8580_PST.dat"),
    ],
];

/// The waveform for selector bits 0-2 (triangle, sawtooth, pulse) at the accumulator's
/// upper 12 bits. Two or three of them together come from reSID's samples of real chips.
fn base_wave(model: Model, w: u8, ix: u32) -> u32 {
    let combined = |k: usize| (COMBINED[(model == Model::Mos8580) as usize][k][ix as usize] as u32) << 4;
    let tri = || {
        let a = ix << 12;
        let m = if a & 0x800000 != 0 { 0xffff_ffff } else { 0 };
        ((a ^ m) >> 11) & 0xffe
    };
    match w & 7 {
        1 => tri(),
        2 => ix,
        3 => combined(0),
        5 => combined(1),
        6 => combined(2),
        7 => combined(3),
        _ => 0xfff, // 0, 4: pulse (masked by the pulse level)
    }
}

impl Osc {
    fn set_noise_output(&mut self) {
        let s = self.shift;
        self.noise_out = ((s & 0x100000) >> 9)
            | ((s & 0x040000) >> 8)
            | ((s & 0x004000) >> 5)
            | ((s & 0x000800) >> 3)
            | ((s & 0x000200) >> 2)
            | ((s & 0x000020) << 1)
            | ((s & 0x000004) << 3)
            | ((s & 0x000001) << 4);
    }

    fn clock_shift(&mut self) {
        let bit0 = ((self.shift >> 22) ^ (self.shift >> 17)) & 1;
        self.shift = ((self.shift << 1) | bit0) & 0x7fffff;
        self.set_noise_output();
    }

    /// Combined waveforms with noise pull the shift register's output bits low.
    fn write_shift_register(&mut self) {
        let w = self.out;
        self.shift &= !((1 << 20) | (1 << 18) | (1 << 14) | (1 << 11) | (1 << 9) | (1 << 5) | (1 << 2) | 1)
            | ((w & 0x800) << 9)
            | ((w & 0x400) << 8)
            | ((w & 0x200) << 5)
            | ((w & 0x100) << 3)
            | ((w & 0x080) << 2)
            | ((w & 0x040) >> 1)
            | ((w & 0x020) >> 3)
            | ((w & 0x010) >> 4);
        self.noise_out &= w;
    }

    fn shift_bitfade(&mut self, model: Model) {
        self.shift |= 1;
        self.shift |= self.shift << 1;
        self.set_noise_output();
        if self.shift != 0x7fffff {
            self.shift_reset = model.shift_reset().1;
        }
    }

    fn wave_bitfade(&mut self, model: Model) {
        self.out &= self.out >> 1;
        self.osc3 = self.out;
        if self.out != 0 {
            self.floating_ttl = model.floating().1;
        }
    }

    /// The accumulator's cycle.
    fn clock(&mut self, model: Model) {
        if self.test {
            if self.shift_reset > 0 {
                self.shift_reset -= 1;
                if self.shift_reset == 0 {
                    self.shift_bitfade(model);
                }
            }
            self.pulse = 0xfff;
        } else {
            let next = (self.acc + self.freq) & 0xffffff;
            let set = !self.acc & next;
            self.acc = next;
            self.msb_rising = set & 0x800000 != 0;
            // the noise register shifts two cycles after bit 19 rises
            if set & 0x080000 != 0 {
                self.shift_pipe = 2;
            } else if self.shift_pipe > 0 {
                self.shift_pipe -= 1;
                if self.shift_pipe == 0 {
                    self.clock_shift();
                }
            }
        }
    }

    /// The output's cycle (`src_acc`: the ring modulation source's accumulator).
    fn set_output(&mut self, model: Model, src_acc: u32) {
        if self.waveform != 0 {
            let ix = ((self.acc ^ (!src_acc & self.ring_msb_mask)) >> 12) & 0xfff;
            let masks = (self.no_pulse | self.pulse) & (self.no_noise | self.noise_out);
            self.out = base_wave(model, self.waveform, ix) & masks;
            if self.waveform & 0xc == 0xc {
                let n = self.out;
                self.out = match model {
                    Model::Mos6581 => {
                        if n < 0xf00 {
                            0
                        } else {
                            n & (n << 1) & (n << 2) & 0xfff
                        }
                    }
                    Model::Mos8580 => {
                        if n < 0xfc0 {
                            n & (n << 1) & 0xfff
                        } else {
                            0xfc0
                        }
                    }
                };
            }
            // the 8580's triangle and sawtooth reach OSC3 a cycle late
            if self.waveform & 3 != 0 && model == Model::Mos8580 {
                self.osc3 = self.tri_saw_pipe & masks;
                self.tri_saw_pipe = base_wave(model, self.waveform, ix);
            } else {
                self.osc3 = self.out;
            }
            if self.waveform & 2 != 0 && self.waveform & 0xd != 0 && model == Model::Mos6581 {
                self.acc &= (self.out << 12) | 0x7fffff;
            }
            if self.waveform > 8 && !self.test && self.shift_pipe != 1 {
                self.write_shift_register();
            }
        } else if self.floating_ttl > 0 {
            self.floating_ttl -= 1;
            if self.floating_ttl == 0 {
                self.wave_bitfade(model);
            }
        }
        self.pulse = if (self.acc >> 12) >= self.pw { 0xfff } else { 0 };
    }

    /// `k` cycles at once, as `clock` would do them (no sync, no writes to the shift
    /// register, no pipeline pending, countdowns not reaching 0). The outputs are left to
    /// the single cycle that follows; the pulse level and the 8580's triangle/sawtooth
    /// latch are set as that cycle expects (see `Sid::finish_jump`).
    fn jump(&mut self, k: u64) {
        if self.test {
            if self.shift_reset > 0 {
                self.shift_reset -= k as i64;
            }
        } else if self.freq != 0 {
            let (a, f) = (self.acc as u64, self.freq as u64);
            let crossings = |i: u64| (a + i * f + 0x80000) >> 20;
            let edges = crossings(k) - crossings(0);
            // the shift of an edge in the last two cycles is still in the pipeline
            let pending = if crossings(k) > crossings(k - 1) {
                2
            } else if k >= 2 && crossings(k - 1) > crossings(k - 2) {
                1
            } else {
                0
            };
            for _ in 0..edges - (pending > 0) as u64 {
                self.clock_shift();
            }
            self.shift_pipe = pending;
            self.acc = ((a + k * f) & 0xffffff) as u32;
            self.msb_rising = false;
        }
        if self.waveform == 0 && self.floating_ttl > 0 {
            self.floating_ttl -= k as i64;
        }
    }

    fn write_control(&mut self, v: u8, model: Model) {
        let prev = self.waveform;
        let test_prev = self.test;
        self.waveform = v >> 4;
        self.test = v & 8 != 0;
        self.sync = v & 2 != 0;
        self.ring_msb_mask = (((!v as u32) >> 5) & ((v as u32) >> 2) & 1) << 23;
        self.no_noise = if self.waveform & 8 != 0 { 0 } else { 0xfff };
        self.no_pulse = if self.waveform & 4 != 0 { 0 } else { 0xfff };
        if !test_prev && self.test {
            self.acc = 0;
            self.shift_pipe = 0;
            self.shift_reset = model.shift_reset().0;
            self.pulse = 0xfff;
        } else if test_prev && !self.test {
            if pre_writeback(prev, self.waveform, model == Model::Mos6581) {
                self.write_shift_register();
            }
            let bit0 = (!self.shift >> 17) & 1;
            self.shift = ((self.shift << 1) | bit0) & 0x7fffff;
            self.set_noise_output();
        }
        if self.waveform == 0 && prev != 0 {
            self.floating_ttl = model.floating().0;
        }
    }
}

/// When the test bit is released, a combined waveform with noise writes into the shift
/// register first (but not in some combinations).
fn pre_writeback(prev: u8, now: u8, is6581: bool) -> bool {
    if prev <= 8 {
        return false;
    }
    if prev == 0xc && (is6581 || (now != 0x9 && now != 0xe)) {
        return false;
    }
    !(is6581 && ((prev & 3 == 1 && now & 3 == 2) || (prev & 3 == 2 && now & 3 == 1)))
}

#[derive(Clone, Debug)]
pub struct Sid {
    pub model: Model,
    /// The last value written to each register ($D400-$D41F; $D419-$D41C are read-only).
    pub regs: [u8; 0x20],
    pub env: [Envelope; 3],
    pub osc: [Osc; 3],
    /// Everything has been clocked through the cycles before this one.
    clock: u64,
    /// The data bus: the last value written or read, and when.
    bus: u8,
    bus_at: u64,
    /// Which voices have sounded at a sync since `take_heard`.
    heard: [bool; 3],
    /// When set, every cycle is clocked and mixed into samples (`start_audio`).
    pub audio: Option<Audio>,
    /// The seed of the C library's `rand()` the filter noise comes from: VICE's `-seed`
    /// (`C64::with_seed` sets it; 1 by default).
    pub noise_seed: u64,
    /// Its clock in Hz: PAL's, or NTSC's (`C64Bus::set_video`); a recording is made with it.
    pub(crate) clock_hz: u32,
}

crate::state::walk_fields!(Sid {
    clock_hz, model, regs, env, osc, clock, bus, bus_at, noise_seed,
} tools {
    heard, audio,
});

/// The SID's sound as VICE 3.10 renders it (`crate::sidsound`, reSID 1.0 with the new
/// 8580 filter): each voice's waveform and envelope DACs, the filter and mixer, the
/// volume, the C64's output filter, resampled to `rate` with reSID's FIR filter.
#[derive(Clone)]
pub struct Audio {
    pub rate: u32,
    /// The cycle at which the renderer starts: filter at rest, noise at its first value,
    /// sample grid at 0 (`VICE_SOUND_START`).
    pub start: u64,
    filter: crate::sidsound::Filter,
    ext: crate::sidsound::ExternalFilter,
    resampler: crate::sidsound::Resampler,
    pub samples: Vec<i16>,
}

/// Only for a loaded state, which then says what it is.
impl Default for Audio {
    fn default() -> Self {
        Audio::new(Model::default(), 8_000, 0)
    }
}

/// All but the samples: a recording that goes on in a loaded machine gives the samples this
/// one would have given from there on.
impl crate::state::Walk for Audio {
    fn walk(&mut self, w: &mut crate::state::Walker) {
        let (mut model, mut rate, mut clock_hz) = (self.filter.model(), self.rate, self.resampler.clock_hz);
        w.field("model", &mut model);
        w.field("rate", &mut rate);
        w.field("clock_hz", &mut clock_hz);
        if w.loading() {
            if !(8_000..=96_000).contains(&rate) || !(900_000..1_100_000).contains(&clock_hz) {
                return w.fail("no such recording");
            }
            *self = Audio::new(model, rate, 0);
            self.resampler = crate::sidsound::Resampler::with_clock(model, rate, clock_hz);
        }
        w.field("start", &mut self.start);
        w.field("filter", &mut self.filter);
        w.field("ext", &mut self.ext);
        w.field("resampler", &mut self.resampler);
    }
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Audio({} Hz, {} samples)", self.rate, self.samples.len())
    }
}

/// VICE makes its sound SID at cycle 63 after power-on: from there its filter noise and
/// sample grid run. Found by matching VICE's wav sample for sample (a game, `-seed 1`:
/// 225,760 of 225,760 samples identical).
pub const VICE_SOUND_START: u64 = 63;

/// VICE's wav (`-sound -sounddev wav`, 44.1 kHz) of an autostarted program
/// (`-autostartprgmode 1 +autostart-delay-random`) begins with this sample of r65's,
/// 2 samples before the program's start (`C64::autostart_like_vice`). Measured on a game,
/// other programs and `tests/data/vice/sidsound.prg`, pinned by its sound test.
pub const VICE_WAV_FIRST: usize = 132_295;

impl Audio {
    /// `noise_skip`: how many `rand()` calls came before the filter noise (`sidsound::noise_table`).
    /// A `rate` outside 8,000-96,000 is 48,000, as VICE's sound setup makes it.
    pub fn new(model: Model, rate: u32, noise_skip: u64) -> Audio {
        Audio::with_seed(model, rate, 1, noise_skip)
    }

    /// `new` with `rand()` seeded with `seed` (`sidsound::noise_table_seeded`).
    pub fn with_seed(model: Model, rate: u32, seed: u64, noise_skip: u64) -> Audio {
        let rate = if (8_000..=96_000).contains(&rate) { rate } else { 48_000 };
        Audio {
            rate,
            start: VICE_SOUND_START,
            filter: crate::sidsound::Filter::new(model, crate::sidsound::noise_table_seeded(seed, noise_skip)),
            ext: Default::default(),
            resampler: crate::sidsound::Resampler::new(model, rate),
            samples: Vec::new(),
        }
    }

    /// One cycle of sound from the SID's state after that cycle.
    #[inline]
    fn cycle(&mut self, sid: &Sid, t: u64) {
        if t < self.start {
            return;
        }
        let f = &mut self.filter;
        let v = |i: usize| f.voice(sid.osc[i].out, sid.env[i].counter);
        let (a, b, c) = (v(0), v(1), v(2));
        f.clock(a, b, c);
        self.ext.clock(f.output());
        if let Some(s) = self.resampler.cycle(self.ext.output()) {
            self.samples.push(s);
        }
    }

    /// Mute voices: bit 0-2 set = voice 1-3 silent (taken out of the filter and the mix,
    /// as VICE's voice mask does; the voice still runs, $D41B/$D41C are unchanged).
    pub fn mute(&mut self, voices: u8) {
        self.filter.set_voice_mask(!voices & 0x07); // EXT IN stays off, as in VICE
    }

    /// Silence the volume register's digis: the sound keeps volume `v` whatever $D418's
    /// low nibble says (the register itself is written as usual). The difference to a
    /// normal render is what the volume writes add: digis, fades.
    pub fn fix_volume(&mut self, v: u8) {
        self.filter.set_fixed_volume(Some(v));
    }

    /// The end of `fix_volume`: the volume is $D418's again.
    pub fn free_volume(&mut self) {
        self.filter.set_fixed_volume(None);
    }

    /// The samples as a 16-bit mono WAV file.
    pub fn wav(&self) -> Vec<u8> {
        self.wav_from(0)
    }

    /// The most samples a WAV file holds (its sizes are 32-bit): 6.7 hours at 44.1 kHz.
    pub const WAV_MAX_SAMPLES: usize = (u32::MAX as usize - 36) / 2;

    /// The samples from index `first` on as a 16-bit mono WAV file.
    ///
    /// # Panics
    /// With more than `WAV_MAX_SAMPLES` samples.
    pub fn wav_from(&self, first: usize) -> Vec<u8> {
        let samples = &self.samples[first.min(self.samples.len())..];
        assert!(samples.len() <= Self::WAV_MAX_SAMPLES, "{} samples: more than a WAV file holds", samples.len());
        let data = samples.len() as u32 * 2;
        let mut w = Vec::with_capacity(44 + data as usize);
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes()); // PCM
        w.extend_from_slice(&1u16.to_le_bytes()); // mono
        w.extend_from_slice(&self.rate.to_le_bytes());
        w.extend_from_slice(&(self.rate * 2).to_le_bytes());
        w.extend_from_slice(&2u16.to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data.to_le_bytes());
        for s in samples {
            w.extend_from_slice(&s.to_le_bytes());
        }
        w
    }
}

impl Sid {
    /// A copy without the sound renderer (`audio` is `None`), cheap enough for `peek`,
    /// which copies on every read. `clone` copies the renderer too.
    fn without_audio(&self) -> Sid {
        Sid {
            model: self.model,
            regs: self.regs,
            env: self.env.clone(),
            osc: self.osc.clone(),
            clock: self.clock,
            bus: self.bus,
            bus_at: self.bus_at,
            heard: self.heard,
            audio: None,
            noise_seed: self.noise_seed,
            clock_hz: self.clock_hz,
        }
    }
}

impl Sid {
    /// Power-on at cycle `clock`.
    pub fn new(clock: u64) -> Sid {
        Sid {
            model: Model::default(),
            regs: [0; 0x20],
            env: Default::default(),
            osc: Default::default(),
            clock,
            bus: 0,
            bus_at: 0,
            heard: [false; 3],
            audio: None,
            noise_seed: 1,
            clock_hz: 985_248,
        }
    }

    /// One cycle of the oscillators, in reSID's order: all accumulators, then hard sync,
    /// then the outputs.
    fn osc_step(&mut self) {
        let m = self.model;
        for o in &mut self.osc {
            o.clock(m);
        }
        for v in 0..3 {
            let (src, dest) = ((v + 2) % 3, (v + 1) % 3);
            // a source synced in the same cycle as its MSB rises does not sync on
            if self.osc[v].msb_rising && self.osc[dest].sync && !(self.osc[v].sync && self.osc[src].msb_rising) {
                self.osc[dest].acc = 0;
            }
        }
        for v in 0..3 {
            let src = self.osc[(v + 2) % 3].acc;
            self.osc[v].set_output(m, src);
        }
    }

    /// How many cycles the oscillators may jump now (0: step one by one).
    fn osc_jump_room(&self) -> u64 {
        let m = self.model;
        let mut room = u64::MAX;
        for o in &self.osc {
            let writes_back = o.waveform > 8 || (m == Model::Mos6581 && o.waveform & 2 != 0 && o.waveform & 0xd != 0);
            if o.sync || o.shift_pipe != 0 || writes_back {
                return 0;
            }
            if o.test && o.shift_reset > 0 {
                room = room.min(o.shift_reset as u64 - 1);
            }
            if o.waveform == 0 && o.floating_ttl > 0 {
                room = room.min(o.floating_ttl as u64 - 1);
            }
        }
        room
    }

    fn osc_clock(&mut self, mut n: u64) {
        let m = self.model;
        while n > 0 {
            let k = self.osc_jump_room().min(n - 1);
            if k >= 2 {
                for o in &mut self.osc {
                    o.jump(k);
                }
                // what the jump's last cycle leaves for the next one: the pulse level and
                // the 8580's triangle/sawtooth latch
                for v in 0..3 {
                    let src = self.osc[(v + 2) % 3].acc;
                    let o = &mut self.osc[v];
                    if o.waveform != 0 {
                        let ix = ((o.acc ^ (!src & o.ring_msb_mask)) >> 12) & 0xfff;
                        if o.waveform & 3 != 0 && m == Model::Mos8580 {
                            o.tri_saw_pipe = base_wave(m, o.waveform, ix);
                        }
                    }
                    o.pulse = if (o.acc >> 12) >= o.pw { 0xfff } else { 0 };
                }
                n -= k;
            }
            self.osc_step();
            n -= 1;
        }
    }

    /// Bring everything up to cycle `t` (all cycles before it).
    pub fn sync(&mut self, t: u64) {
        if t > self.clock {
            if let Some(mut a) = self.audio.take() {
                // every cycle, for the sound
                for c in self.clock..t {
                    for e in &mut self.env {
                        e.clock(1);
                    }
                    self.osc_step();
                    a.cycle(self, c);
                }
                self.audio = Some(a);
            } else {
                for e in &mut self.env {
                    e.clock(t - self.clock);
                }
                self.osc_clock(t - self.clock);
            }
            self.clock = t;
        }
        self.listen();
    }

    /// Whether voice `v` (0-2) is sounding now: its envelope above zero, a waveform
    /// selected and not held by the test bit, a frequency, and the volume up.
    pub fn sounding(&self, v: usize) -> bool {
        self.env[v].counter > 0 && self.voice_set(v)
    }

    /// The registers let voice `v` sound: a waveform without the test bit, a frequency,
    /// the volume up (they change only at writes).
    fn voice_set(&self, v: usize) -> bool {
        let r = &self.regs[v * 7..v * 7 + 7];
        let freq = r[0] as u16 | (r[1] as u16) << 8;
        r[4] & 0xf0 != 0 && r[4] & 0x08 == 0 && freq != 0 && self.regs[0x18] & 15 != 0
    }

    /// Note which voices sounded since the last look: the envelope above zero at any cycle
    /// in between (a short note can rise and fall between two accesses), the registers
    /// as they were.
    fn listen(&mut self) {
        for v in 0..3 {
            let e = &mut self.env[v];
            let up = e.was_up || e.counter > 0;
            e.was_up = false;
            self.heard[v] |= up && self.voice_set(v);
        }
    }

    /// Which voices sounded since the last call (at any cycle: checked at each SID access
    /// and when asked).
    pub fn take_heard(&mut self) -> [bool; 3] {
        std::mem::take(&mut self.heard)
    }

    /// A write in cycle `t`.
    pub fn write(&mut self, t: u64, reg: u8, v: u8) {
        self.sync(t);
        let reg = reg & 0x1f;
        self.regs[reg as usize] = v;
        self.bus = v;
        self.bus_at = t;
        let voice = (reg / 7) as usize;
        let m = self.model;
        let o = &mut self.osc[voice.min(2)];
        match reg {
            0x00 | 0x07 | 0x0e => o.freq = (o.freq & 0xff00) | v as u32,
            0x01 | 0x08 | 0x0f => o.freq = (o.freq & 0xff) | (v as u32) << 8,
            0x02 | 0x09 | 0x10 | 0x03 | 0x0a | 0x11 => {
                o.pw = if reg % 7 == 2 { (o.pw & 0xf00) | v as u32 } else { (o.pw & 0xff) | ((v as u32 & 15) << 8) };
                o.pulse = if (o.acc >> 12) >= o.pw { 0xfff } else { 0 };
            }
            0x04 | 0x0b | 0x12 => {
                self.env[voice].write_control(v);
                self.osc[voice].write_control(v, m);
                if self.osc[voice].waveform != 0 {
                    let src = self.osc[(voice + 2) % 3].acc;
                    self.osc[voice].set_output(m, src);
                }
            }
            0x05 | 0x0c | 0x13 => self.env[voice].write_attack_decay(v),
            0x06 | 0x0d | 0x14 => self.env[voice].write_sustain_release(v),
            _ => {}
        }
        if let Some(a) = &mut self.audio {
            a.filter.write(reg, v);
        }
        self.listen();
    }

    /// A read in cycle `t` of register `reg` (0-$1F). The pots ($19, $1A) read $FF (no
    /// paddles); the write-only registers give the data bus's last value until it fades.
    pub fn read(&mut self, t: u64, reg: u8) -> u8 {
        self.sync(t);
        let v = match reg & 0x1f {
            0x19 | 0x1a => return 0xff,
            0x1b => (self.osc[2].osc3 >> 4) as u8,
            0x1c => self.env[2].env3,
            _ => return self.bus_value(t),
        };
        self.bus = v;
        self.bus_at = t;
        v
    }

    fn bus_value(&self, t: u64) -> u8 {
        // (a look into the past, before the last access, sees that access's value)
        if t.saturating_sub(self.bus_at) < self.model.bus_ttl() {
            self.bus
        } else {
            0
        }
    }

    /// What a read in cycle `t` would see, without changing anything.
    pub fn peek(&self, t: u64, reg: u8) -> u8 {
        let mut s = self.without_audio();
        s.read(t, reg)
    }

    /// From now on render sound at `rate` samples per second (see `Audio`; 8,000-96,000,
    /// else 48,000 as in VICE), the filter noise seeded as VICE's `-seed` seeds it
    /// (`noise_seed`). Started late, the filter gets $D415-$D418 as they are, its analogue
    /// state starts at rest.
    pub fn start_audio(&mut self, rate: u32) {
        let mut a = Audio::with_seed(self.model, rate, self.noise_seed, 0);
        if self.clock_hz != 985_248 {
            a.resampler = crate::sidsound::Resampler::with_clock(self.model, a.rate, self.clock_hz);
        }
        for r in 0x15..=0x18 {
            a.filter.write(r, self.regs[r as usize]);
        }
        self.audio = Some(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCK: f64 = 985_248.0;

    /// The jumps give what cycle-by-cycle stepping gives, through every state.
    #[test]
    fn jumps_match_single_steps() {
        let mut a = Sid::new(0);
        let mut b = Sid::new(0);
        let script: &[(u64, u8, u8)] = &[
            (100, 0x13, 0x22),
            (100, 0x14, 0x84),
            (500, 0x12, 0x21),
            (40_000, 0x12, 0x20),
            (3_000, 0x12, 0x21),
            (700, 0x13, 0x00), // attack rate lowered below the counter: the delay bug
            (90_000, 0x12, 0x20),
            (200_000, 0x14, 0x8f),
            (60_000, 0x13, 0xf0),
            (5, 0x12, 0x21),
            (9, 0x12, 0x20),
            (300_000, 0x12, 0x21),
        ];
        let mut t = 0;
        let mut levels = Vec::new();
        for &(dt, reg, v) in script {
            for _ in 0..dt {
                t += 1;
                for e in &mut b.env {
                    e.step();
                }
                b.clock = t;
                if t % 97 == 0 {
                    assert_eq!(a.read(t, 0x1c), b.env[2].env3, "cycle {t}");
                    levels.push(a.env[2].counter);
                }
            }
            a.write(t, reg, v);
            b.write(t, reg, v);
        }
        assert_eq!(a.env[2].counter, b.env[2].counter);
        // the script went through all of it: up to $ff, down to the sustain level, to 0
        assert!(levels.contains(&0xff) && levels.contains(&0x88) && levels.contains(&0));
    }

    /// The oscillators' jumps give what cycle-by-cycle stepping gives: every waveform,
    /// ring modulation, sync, the test bit and its slow fill of the shift register, a
    /// floating output fading, combined waveforms with noise, tiny frequencies, both chips.
    #[test]
    fn oscillator_jumps_match_single_steps() {
        for model in [Model::Mos8580, Model::Mos6581] {
            let script: &[(u64, u8, u8)] = &[
                (10, 0x0e, 0xff),
                (10, 0x0f, 0xff),
                (10, 0x12, 0x80), // noise, fastest
                (5_000, 0x0e, 0x03),
                (10, 0x0f, 0x00), // noise, freq 3: an edge every 350,000 cycles
                (900_000, 0x0f, 0x12),
                (10, 0x12, 0x20), // sawtooth
                (3_000, 0x07, 0x21),
                (10, 0x08, 0x03),
                (10, 0x12, 0x14), // triangle ringed by voice 2
                (3_000, 0x10, 0x00),
                (10, 0x11, 0x08),
                (10, 0x12, 0x40), // pulse
                (3_000, 0x11, 0x03),
                (2_000, 0x12, 0x88), // test bit on noise
                (3_000_000, 0x12, 0x80), // the shift register filled with ones, released
                (5_000, 0x12, 0x22), // sawtooth synced to voice 2
                (5_000, 0x12, 0x90), // noise and triangle: writes into the shift register
                (5_000, 0x12, 0xc0), // noise and pulse
                (5_000, 0x12, 0x70), // pulse, sawtooth and triangle
                (5_000, 0x12, 0x00), // floating
                (5_000_000, 0x00, 0x01), // faded; voice 1 at freq 1
                (10, 0x04, 0x20),
                (2_000_000, 0x04, 0x00),
            ];
            let mut every = Sid::new(0);
            let mut sparse = Sid::new(0);
            let mut step = Sid::new(0);
            for s in [&mut every, &mut sparse, &mut step] {
                s.model = model;
            }
            let mut t = 0;
            let same = |a: &Sid, b: &Sid, t: u64| {
                for v in 0..3 {
                    let (x, y) = (&a.osc[v], &b.osc[v]);
                    assert_eq!(
                        (x.acc, x.shift, x.out, x.osc3, x.pulse, x.shift_pipe, x.floating_ttl, x.shift_reset, x.tri_saw_pipe),
                        (y.acc, y.shift, y.out, y.osc3, y.pulse, y.shift_pipe, y.floating_ttl, y.shift_reset, y.tri_saw_pipe),
                        "{model:?}, voice {v}, cycle {t}"
                    );
                }
            };
            for &(dt, reg, v) in script {
                for _ in 0..dt {
                    t += 1;
                    step.osc_step();
                    step.clock = t;
                    if t % 13 == 0 && dt < 10_000 {
                        every.sync(t);
                        same(&every, &step, t);
                    }
                }
                every.sync(t);
                sparse.sync(t);
                same(&every, &step, t);
                same(&sparse, &step, t);
                for s in [&mut every, &mut sparse, &mut step] {
                    s.write(t, reg, v);
                }
            }
        }
    }

    #[test]
    fn attack_decay_sustain_release_timing() {
        let mut s = Sid::new(0);
        s.write(0, 0x18, 0x0f);
        s.write(0, 0x0e, 0x00);
        s.write(0, 0x0f, 0x10);
        s.write(0, 0x14, 0xa0); // sustain $aa, release 0
        s.sync(10_000); // from $aa down to 0 at power-on (about 6,040 cycles)
        assert_eq!(s.env[2].counter, 0);
        s.write(10_000, 0x12, 0x11); // triangle, gate on: attack 0, decay 0
        s.sync(10_000 + 9 * 600);
        assert_eq!(s.env[2].counter, 0xaa); // up to $ff, down to the sustain level
        assert!(s.sounding(2) && !s.sounding(0));
        s.write(s.clock, 0x12, 0x10);
        s.sync(s.clock + 200_000);
        assert_eq!(s.env[2].counter, 0);
        assert!(!s.sounding(2));
        assert_eq!(s.take_heard(), [false, false, true]);
        assert_eq!(s.take_heard(), [false, false, false]);
    }

    /// The sound: a 440 Hz pulse on voice 1 comes out at 440 Hz, the volume register
    /// scales it, and rendering it changes nothing a program can read.
    #[test]
    fn audio_plays_the_pitch_and_reads_stay_the_same() {
        let mut a = Sid::new(0);
        a.start_audio(44_100);
        let mut b = Sid::new(0);
        let freq: u16 = (440.0 * 16_777_216.0 / CLOCK).round() as u16;
        let mut t = 0;
        for (reg, v) in [(0x00, freq as u8), (0x01, (freq >> 8) as u8), (0x03, 0x08), (0x05, 0x00), (0x06, 0xf0), (0x18, 0x0f), (0x04, 0x41)] {
            t += 10;
            a.write(t, reg, v);
            b.write(t, reg, v);
        }
        for _ in 0..2000 {
            t += 491; // reads at odd distances, through the sound's per-cycle path
            assert_eq!(a.read(t, 0x1b), b.read(t, 0x1b), "cycle {t}");
            assert_eq!(a.read(t, 0x1c), b.read(t, 0x1c), "cycle {t}");
        }
        let loud = a.audio.as_ref().unwrap().samples.clone();
        // samples from cycle 63 on, as in VICE
        let expected = ((t - VICE_SOUND_START) as f64 * 44_100.0 / CLOCK) as usize;
        assert!(loud.len().abs_diff(expected) <= 1, "{} samples, about {expected} expected", loud.len());
        // after the output filter settles: one rising zero crossing per period
        let s = &loud[4410..];
        let ups = s.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f64;
        let hz = ups * 44_100.0 / s.len() as f64;
        assert!((hz - 440.0).abs() < 2.0, "{hz} Hz");
        let rms = |x: &[i16]| (x.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
        // volume 5 instead of 15: a third as loud
        a.write(t, 0x18, 0x05);
        a.sync(t + 400_000);
        let n = loud.len();
        let quiet = &a.audio.as_ref().unwrap().samples[n + 4410..];
        let ratio = rms(quiet) / rms(s);
        assert!((ratio - 1.0 / 3.0).abs() < 0.03, "{ratio}");
        // a well-formed WAV header
        let w = a.audio.as_ref().unwrap().wav();
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..16], b"WAVEfmt ");
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize, w.len() - 44);
    }

    /// A voice set up to sound: sawtooth at volume 15 with the given envelope.
    fn saw(s: &mut Sid, t: u64, ad: u8, sr: u8) {
        for (reg, v) in [(0x18, 0x0f), (0x00, 0x00), (0x01, 0x10), (0x05, ad), (0x06, sr), (0x04, 0x21)] {
            s.write(t, reg, v);
        }
    }

    #[test]
    fn a_note_between_two_accesses_is_heard() {
        // ADSR $00/$00: up and back down to zero within a few hundred cycles
        let mut s = Sid::new(0);
        saw(&mut s, 100, 0x00, 0x00);
        s.take_heard();
        s.sync(20_000);
        assert_eq!(s.env[0].counter, 0);
        assert_eq!(s.take_heard(), [true, false, false]);
        s.sync(40_000);
        assert_eq!(s.take_heard(), [false; 3]);
    }

    #[test]
    fn audio_started_late_gets_the_volume_and_filter() {
        for model in [Model::Mos6581, Model::Mos8580] {
            let mut s = Sid::new(0);
            s.model = model;
            saw(&mut s, 100, 0x00, 0xf0);
            s.sync(20_000);
            s.start_audio(44_100);
            s.sync(20_000 + 985_248 / 4);
            let peak = s.audio.as_ref().unwrap().samples[2000..].iter().map(|v| v.unsigned_abs()).max().unwrap();
            assert!(peak > 1000, "{model:?}: peak {peak}");
        }
    }

    #[test]
    fn rates_outside_vices_range_are_48k_and_the_fixed_volume_keeps_the_filter() {
        assert_eq!(Audio::new(Model::Mos8580, 3_000, 0).rate, 48_000);
        assert_eq!(Audio::new(Model::Mos8580, 0, 0).rate, 48_000);
        assert_eq!(Audio::new(Model::Mos8580, 96_000, 0).rate, 96_000);
        // voice 1 through the low-pass at volume 15: --mute d keeps it sounding
        let peak = |fix: bool| {
            let mut s = Sid::new(0);
            s.start_audio(44_100);
            s.write(50, 0x16, 0xff);
            s.write(50, 0x17, 0x01);
            saw(&mut s, 100, 0x00, 0xf0);
            s.write(100, 0x18, 0x1f);
            if fix {
                s.audio.as_mut().unwrap().fix_volume(15);
            }
            s.sync(985_248 / 4);
            s.audio.as_ref().unwrap().samples[2000..].iter().map(|v| v.unsigned_abs()).max().unwrap()
        };
        let (free, fixed) = (peak(false), peak(true));
        assert!(free > 1000 && fixed == free, "{free} {fixed}");
    }

    #[test]
    fn the_noise_follows_the_seed_as_macos_rand() {
        use crate::sidsound::{noise_table, noise_table_seeded};
        assert_eq!(noise_table_seeded(1, 0), noise_table(0));
        // srand(2): 33614, 564950498, ...; srand(0) and srand(2^32 + 1) as the C library
        assert_eq!(noise_table_seeded(2, 0)[..2], [33614, 564_950_498 % (1 << 19)]);
        assert_eq!(noise_table_seeded(0, 0)[0], 520_932_930 % (1 << 19));
        assert_eq!(noise_table_seeded((1 << 32) + 1, 0), noise_table(0));
    }
}
