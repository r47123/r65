//! The VIC-II's picture, cycle by cycle: a port of the draw pipeline of VICE 3.10's x64sc
//! (`src/viciisc/vicii-draw-cycle.c`, GPL-2.0-or-later, by Daniel Kahlin and the VICE team)
//! for the 8565, VICE's default chip (no colour latency, the grey dot), and the older 6569
//! (`old`: colours one pixel later, no grey dot, the modes of $D011 and $D01C switch at
//! other pixels).
//!
//! The machine (`crate::c64`) records per raster line what the pipeline needs: the
//! registers at the line's start, every register write with its cycle, the 40 graphics
//! bytes as the g-accesses fetched them (each in its own cycle, with the registers and bank
//! of that cycle), the matrix buffer, the border flip-flops at the line's start and the
//! sprite data the line loads. `Draw` replays a line cycle by cycle as VICE's
//! `vicii_draw_cycle` does: so a register written in the middle of a line lands on the pixel
//! where VICE shows it (raster splits, colour bars, side-border tricks, sprite X changes).
//!
//! Cycles are counted from 0 (`k`), as VICE's `raster_cycle` and r65's line cycle: the
//! chip's cycle 1 is 0. A CPU write in cycle `k` is seen from cycle `k + 1` on. The draw of
//! cycle `k` writes 8 pixels showing what cycle `k - 1` rendered; the picture's column `p`
//! comes from the draw of cycle `14 + p / 8` (picture X 32 = sprite X 24 = display X 0).
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

use crate::c64::Video;

/// The cycles of the longest line (NTSC).
const MAX_CYCLES: usize = 65;
/// Most register writes one line can have: one per cycle.
pub(crate) const MAX_WRITES: usize = MAX_CYCLES;

/// The VIC's border flip-flops: vertical (and the one it is set from at the left edge), main,
/// and the state the border unit draws with (the main flip-flop of the cycle before).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Border {
    pub vb: bool,
    pub svb: bool,
    pub main: bool,
    pub state: bool,
}

crate::state::walk_fields!(Border {
    vb, svb, main, state,
});

impl Border {
    pub const CLOSED: Border = Border { vb: true, svb: true, main: true, state: true };

    fn bottom(&mut self, line: u16, r11: u8) {
        if line == if r11 & 8 != 0 { 0xfb } else { 0xf7 } {
            self.svb = true;
        }
    }

    /// The left and right edge checks, at the start of cycle `k` (`check_hborder`).
    #[inline]
    fn edges(&mut self, k: usize, line: u16, r11: u8, r16: u8) {
        let csel = r16 & 8 != 0;
        if k == if csel { 16 } else { 17 } {
            self.bottom(line, r11);
            self.vb = self.svb;
            if !self.vb {
                self.main = false;
            }
        }
        if k == if csel { 56 } else { 55 } {
            self.main = true;
        }
    }

    /// The top and bottom checks after cycle `k`'s pixels; in cycle 0 the vertical
    /// flip-flop takes its new value.
    #[inline]
    fn rows(&mut self, k: usize, line: u16, r11: u8) {
        if line == if r11 & 8 != 0 { 0x33 } else { 0x37 } && r11 & 0x10 != 0 {
            self.vb = false;
            self.svb = false;
        }
        self.bottom(line, r11);
        if k == 0 {
            self.vb = self.svb;
        }
    }

    /// The flip-flops after all `cycles` of `line` (the next line starts with them).
    pub fn after_line(line: u16, rec: &LineRec, cycles: usize) -> Border {
        let mut b = rec.border;
        let (mut r11, mut r16) = (rec.regs[0x11], rec.regs[0x16]);
        let mut w = 0;
        let writes = &rec.writes[..rec.nw as usize];
        for k in 0..cycles {
            while w < writes.len() && (writes[w].0 as usize) < k {
                match writes[w].1 {
                    0x11 => r11 = writes[w].2,
                    0x16 => r16 = writes[w].2,
                    _ => {}
                }
                w += 1;
            }
            b.edges(k, line, r11, r16);
            b.state = b.main;
            b.rows(k, line, r11);
        }
        b
    }
}

/// What the VIC did on one raster line, as the draw pipeline needs it.
#[derive(Clone, Copy)]
pub(crate) struct LineRec {
    /// $D000-$D02E at the start of the line.
    pub regs: [u8; 0x2f],
    /// The line's register writes in order: (line cycle, register, value).
    pub writes: [(u8, u8, u8); MAX_WRITES],
    pub nw: u8,
    /// The matrix buffer (codes and colour nibbles) as the line ended.
    pub codes: [u8; 40],
    pub colors: [u8; 40],
    /// Where a badline fetched its first character (bank included) plus $10000; 0 on other lines.
    pub matrix: u32,
    /// The 40 g-accesses (cycles 15-54) and which of them were made in idle state.
    pub gfx: [u8; 40],
    pub idle: u64,
    pub border: Border,
    /// Sprites displayed when the line starts (fresh replays start with it).
    pub spr_on: u8,
    /// Sprite data loaded early in the line (sprites 2-7, cycles 0-9), fetched the line
    /// before; and loaded late in the line (sprites 0 and 1, cycles 58 and 60) for the next.
    pub spr: [[u8; 3]; 8],
    pub spr_next: [[u8; 3]; 8],
    /// Sprites displayed from cycle 58 on (the next line's `spr_on`).
    pub spr_on_next: u8,
}

pub(crate) const EMPTY_LINE: LineRec = LineRec {
    regs: [0; 0x2f],
    writes: [(0, 0, 0); MAX_WRITES],
    nw: 0,
    codes: [0; 40],
    colors: [0; 40],
    matrix: 0,
    gfx: [0; 40],
    idle: 0,
    border: Border::CLOSED,
    spr_on: 0,
    spr: [[0; 3]; 8],
    spr_next: [[0; 3]; 8],
    spr_on_next: 0,
};

impl Default for LineRec {
    fn default() -> Self {
        EMPTY_LINE
    }
}

impl crate::state::Walk for LineRec {
    fn walk(&mut self, w: &mut crate::state::Walker) {
        let Self { regs, writes, nw, codes, colors, matrix, gfx, idle, border, spr_on, spr, spr_next, spr_on_next } = self;
        w.field("nw", nw);
        match writes.get_mut(..*nw as usize) {
            Some(used) => w.field("writes", used), // what lies behind them is never looked at
            None => w.fail("too many register writes"),
        }
        w.field("regs", regs);
        w.field("codes", codes);
        w.field("colors", colors);
        w.field("matrix", matrix);
        w.field("gfx", gfx);
        w.field("idle", idle);
        w.field("border", border);
        w.field("spr_on", spr_on);
        w.field("spr", spr);
        w.field("spr_next", spr_next);
        w.field("spr_on_next", spr_on_next);
    }
}

impl LineRec {
    /// The address of the first character this line fetched for a row, if it did.
    pub fn matrix_at(&self) -> Option<u16> {
        (self.matrix != 0).then_some(self.matrix as u16)
    }

    /// Note a register write in line cycle `k` (kept to one per cycle).
    pub fn write(&mut self, k: u64, reg: u8, v: u8) {
        let n = self.nw as usize;
        if n < MAX_WRITES {
            self.writes[n] = (k as u8, reg, v);
            self.nw += 1;
        } else {
            self.writes[n - 1] = (k as u8, reg, v);
        }
    }
}

// colour codes the render buffer holds until they are resolved: 0-15 are colours
const COL_NONE: u8 = 0x10;
const COL_VBUF_L: u8 = 0x11;
const COL_VBUF_H: u8 = 0x12;
const COL_CBUF: u8 = 0x13;
const COL_CBUF_MC: u8 = 0x14;
const COL_D02X_EXT: u8 = 0x15;
const COL_D020: u8 = 0x20;
const COL_D021: u8 = 0x21;
const COL_D022: u8 = 0x22;
const COL_D023: u8 = 0x23;
const COL_D025: u8 = 0x25;
const COL_D026: u8 = 0x26;
const COL_D027: u8 = 0x27;

/// Pixel colour by video mode (ECM, BMM, MCM) and the two pixel bits.
const COLORS: [u8; 32] = [
    COL_D021, COL_D021, COL_CBUF, COL_CBUF, // standard text
    COL_D021, COL_D022, COL_D023, COL_CBUF_MC, // multicolour text
    COL_VBUF_L, COL_VBUF_L, COL_VBUF_H, COL_VBUF_H, // bitmap
    COL_D021, COL_VBUF_H, COL_VBUF_L, COL_CBUF, // multicolour bitmap
    COL_D02X_EXT, COL_D02X_EXT, COL_CBUF, COL_CBUF, // extended colour text
    COL_NONE, COL_NONE, COL_NONE, COL_NONE, // the invalid modes: black
    COL_NONE, COL_NONE, COL_NONE, COL_NONE,
    COL_NONE, COL_NONE, COL_NONE, COL_NONE,
];

/// What the draw of a cycle knows about the cycle before it (VICE's cycle tables).
#[derive(Clone, Copy)]
struct Flags {
    xpos: u16,
    visible: bool,
    /// Sprite pointer fetch (and first data byte) / second and third data byte: sprite + 1.
    ptr: u8,
    dma: u8,
    spr_disp: bool,
}

/// The VIC's X coordinate of the first pixel of cycle `k`.
pub(crate) const fn xpos(k: usize, v: Video) -> u16 {
    let c = k + 1; // the chip's cycle
    (match v {
        Video::Pal if c <= 13 => 0x190 + 8 * (c - 1),
        _ if c <= 13 => 0x198 + 8 * (c - 1),
        Video::Ntsc if c >= 63 => 8 * (c - 15), // the counter stands still for a cycle
        _ => 8 * (c - 14),
    }) as u16
}

const fn flags_of(k: usize, v: Video) -> Flags {
    let len = v.cycles_per_line() as usize;
    let xpos = xpos(k, v);
    // sprite n: pointer in cycle `sprite_fetch` + 2n (wrapping at the line's end), data in
    // the next one
    let mut ptr = 0;
    let mut dma = 0;
    let mut n = 0;
    while n < 8 {
        let p = (v.sprite_fetch() as usize + 2 * n) % len;
        if k == p {
            ptr = n as u8 + 1;
        }
        if k == (p + 1) % len {
            dma = n as u8 + 1;
        }
        n += 1;
    }
    Flags { xpos, visible: k >= 14 && k <= 53, ptr, dma, spr_disp: k == v.display_check() as usize }
}

/// `flags_of` the cycle before `k`, for each `k` of a line.
const fn flags_before(v: Video) -> [Flags; MAX_CYCLES] {
    let len = v.cycles_per_line() as usize;
    let mut t = [flags_of(len - 1, v); MAX_CYCLES];
    let mut k = 1;
    while k < len {
        t[k] = flags_of(k - 1, v);
        k += 1;
    }
    t
}

/// By `Video`.
static FLAGS: [[Flags; MAX_CYCLES]; 3] =
    [flags_before(Video::Pal), flags_before(Video::OldNtsc), flags_before(Video::Ntsc)];

/// Watches a line being drawn (`Probe`); `()` watches nothing and costs nothing.
pub(crate) trait Watcher {
    /// The draw of cycle `k` begins.
    fn cycle(&mut self, _k: usize) {}
    /// Pixel `i` begins a new graphics byte (the one that entered the pipe two cycles ago).
    fn taken(&mut self) {}
    /// Graphics pixel `i`: the video mode (ECM, BMM, MCM: 16, 8, 4), its two bits, its colour code.
    fn graphic(&mut self, _i: usize, _mode: u8, _bits: u8, _code: u8) {}
    /// A g-access enters the pipe: its column and the index in the matrix buffer.
    fn piped(&mut self, _g: Option<(usize, Option<usize>)>) {}
    fn sprite_loaded(&mut self, _s: usize) {}
    /// Sprite `s` begins at X `x`.
    fn sprite_begins(&mut self, _s: usize, _x: u16) {}
    /// Sprite `s` takes its next pixel (or pair) from the shift register.
    fn sprite_sampled(&mut self, _s: usize) {}
    fn sprite_shifted(&mut self, _s: usize) {}
    /// The sprites with a pixel at `i`, the one on top, its two bits, the colour code if it shows.
    /// `controls`: $D01B, $D01C and $D01D as they are used now.
    fn sprites(&mut self, _i: usize, _mask: u8, _top: usize, _bits: u8, _code: Option<u8>, _controls: [u8; 3]) {}
    fn border(&mut self, _from: usize, _to: usize, _vertical: bool) {}
    /// The eight pixels rendered so far go on the screen in this draw; `grey`: the first one
    /// is the 8565's grey dot.
    fn shown(&mut self, _grey: bool) {}
}

impl Watcher for () {}

/// What one pixel was made of.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Seen {
    /// The colour code: 0-15 a colour the graphics carry themselves, else $20 and up: the
    /// VIC register it comes from.
    pub code: u8,
    pub grey: bool,
    /// The border covers it (because of the top and bottom: true).
    pub border: Option<bool>,
    /// The video mode and the pixel's two bits (bit 1: foreground).
    pub mode: u8,
    pub bits: u8,
    /// The g-access's column and matrix index.
    pub fetch: Option<(usize, Option<usize>)>,
    /// The sprites with a pixel here, the top one, its two bits, and whether it shows.
    pub sprites: u8,
    pub top: usize,
    pub top_bits: u8,
    pub sprite_shows: bool,
    /// $D01B, $D01C and $D01D as this pixel used them.
    pub controls: [u8; 3],
    /// Per sprite: which of its 24 pixels this is, the X it began at.
    pub sprite_pixel: [u8; 8],
    pub sprite_x: [u16; 8],
    /// Per sprite: the draw its data came in, counted from the line's start (the line
    /// before: negative), and the draw it began in.
    pub loaded: [i32; 8],
    pub began: [i32; 8],
    /// The draw that rendered it, likewise.
    pub drawn: i32,
}

/// Watches for one pixel: `pixel` of the draw of cycle `k` on the line after `next_line`.
pub(crate) struct Probe {
    want: (usize, usize),
    armed: bool,
    len: i32,
    k: i32,
    pipe: [Option<(usize, Option<usize>)>; 2],
    fetch: Option<(usize, Option<usize>)>,
    shifts: [u8; 8],
    sampled: [u8; 8],
    x: [u16; 8],
    loaded: [i32; 8],
    began: [i32; 8],
    now: [Seen; 8],
    before: [Seen; 8],
    pub found: Option<Seen>,
}

impl Probe {
    /// For the picture's column `x`. Draw the line before with it, then `next_line`, then the
    /// line itself.
    pub fn new(x: usize, video: Video) -> Probe {
        let len = video.cycles_per_line() as i32;
        let empty = Seen { code: COL_D020, border: Some(false), ..Seen::default() };
        Probe {
            want: (14 + x / 8, x % 8),
            armed: false,
            len,
            k: -len,
            pipe: [None; 2],
            fetch: None,
            shifts: [0; 8],
            sampled: [0; 8],
            x: [0; 8],
            loaded: [i32::MIN; 8],
            began: [i32::MIN; 8],
            now: [empty; 8],
            before: [empty; 8],
            found: None,
        }
    }

    pub fn next_line(&mut self) {
        self.armed = true;
    }
}

impl Watcher for Probe {
    fn cycle(&mut self, k: usize) {
        self.k = k as i32 - if self.armed { 0 } else { self.len };
        self.before = self.now;
        self.now = [Seen::default(); 8];
    }

    fn taken(&mut self) {
        self.fetch = self.pipe[1];
    }

    fn graphic(&mut self, i: usize, mode: u8, bits: u8, code: u8) {
        self.now[i] = Seen { code, mode, bits, fetch: self.fetch, drawn: self.k, ..Seen::default() };
    }

    fn piped(&mut self, g: Option<(usize, Option<usize>)>) {
        self.pipe = [g, self.pipe[0]];
    }

    fn sprite_loaded(&mut self, s: usize) {
        self.shifts[s] = 0;
        self.loaded[s] = self.k;
    }

    fn sprite_begins(&mut self, s: usize, x: u16) {
        self.x[s] = x;
        self.began[s] = self.k;
    }

    fn sprite_sampled(&mut self, s: usize) {
        self.sampled[s] = self.shifts[s];
    }

    fn sprite_shifted(&mut self, s: usize) {
        self.shifts[s] = self.shifts[s].saturating_add(1);
    }

    fn sprites(&mut self, i: usize, mask: u8, top: usize, bits: u8, code: Option<u8>, controls: [u8; 3]) {
        let p = &mut self.now[i];
        p.controls = controls;
        (p.sprites, p.top, p.top_bits, p.sprite_shows) = (mask, top, bits, code.is_some());
        (p.sprite_pixel, p.sprite_x, p.loaded, p.began) = (self.sampled, self.x, self.loaded, self.began);
        p.code = code.unwrap_or(p.code);
    }

    fn border(&mut self, from: usize, to: usize, vertical: bool) {
        for p in &mut self.now[from..to] {
            (p.code, p.border) = (COL_D020, Some(vertical));
        }
    }

    fn shown(&mut self, grey: bool) {
        let (k, i) = self.want;
        if self.armed && self.k == k as i32 {
            self.found = Some(Seen { grey: grey && i == 0, ..self.before[i] });
        }
    }
}

/// The draw pipeline's state (VICE's statics in vicii-draw-cycle.c).
#[derive(Clone)]
pub(crate) struct Draw {
    /// An older chip (VICE's `color_latency`): 6569, 6567.
    old: bool,
    video: Video,
    regs: [u8; 0x2f],
    border: Border,
    // graphics pipe
    gbuf_pipe0: u8,
    cbuf_pipe0: u8,
    vbuf_pipe0: u8,
    gbuf_pipe1: u8,
    cbuf_pipe1: u8,
    vbuf_pipe1: u8,
    xscroll_pipe: u8,
    vmode11_pipe: u8,
    vmode16_pipe: u8,
    vmode16_pipe2: u8,
    gbuf: u8,
    gbuf_mc_flop: bool,
    gbuf_pixel: u8,
    cbuf: u8,
    vbuf: u8,
    dmli: usize,
    // sprites
    sprite_x_pipe: [u16; 8],
    sprite_pri: u8,
    sprite_mc: u8,
    sprite_expx: u8,
    sprite_pending: u8,
    sprite_active: u8,
    sprite_halt: u8,
    sbuf: [u32; 8],
    sbuf_pixel: [u8; 8],
    sbuf_expx_flops: u8,
    sbuf_mc_flops: u8,
    // pixels
    render: [u8; 8],
    pri: [u8; 8],
    pixel: [u8; 8],
    cregs: [u8; 0x2f],
    last_color_reg: u8,
    last_color_value: u8,
    /// A colour register the CPU wrote (VICE's `vicii.last_color_reg`): 0xff = none.
    written_reg: u8,
    written_value: u8,
    /// Collisions found on the line being drawn, and by the draw of each of its cycles.
    pub ss: u8,
    pub sb: u8,
    ss_at: [u8; MAX_CYCLES],
    sb_at: [u8; MAX_CYCLES],
}

crate::state::walk_fields!(Draw {
    old, video, regs, border, gbuf_pipe0, cbuf_pipe0, vbuf_pipe0, gbuf_pipe1, cbuf_pipe1, vbuf_pipe1, xscroll_pipe,
    vmode11_pipe, vmode16_pipe, vmode16_pipe2, gbuf, gbuf_mc_flop, gbuf_pixel, cbuf, vbuf, dmli, sprite_x_pipe,
    sprite_pri, sprite_mc, sprite_expx, sprite_pending, sprite_active, sprite_halt, sbuf, sbuf_pixel,
    sbuf_expx_flops, sbuf_mc_flops, render, pri, pixel, cregs, last_color_reg, last_color_value, written_reg,
    written_value, ss, sb, ss_at, sb_at,
});

impl Default for Draw {
    fn default() -> Self {
        Draw::new(&EMPTY_LINE, false, Video::Pal)
    }
}

impl Draw {
    /// A pipeline that starts with the line `rec` (its colours, displayed sprites, modes).
    pub fn new(rec: &LineRec, old: bool, video: Video) -> Self {
        let mut d = Draw {
            old,
            video,
            regs: rec.regs,
            border: rec.border,
            gbuf_pipe0: 0,
            cbuf_pipe0: 0,
            vbuf_pipe0: 0,
            gbuf_pipe1: 0,
            cbuf_pipe1: 0,
            vbuf_pipe1: 0,
            xscroll_pipe: 0,
            vmode11_pipe: 0,
            vmode16_pipe: 0,
            vmode16_pipe2: 0,
            gbuf: 0,
            gbuf_mc_flop: false,
            gbuf_pixel: 0,
            cbuf: 0,
            vbuf: 0,
            dmli: 0,
            sprite_x_pipe: [0; 8],
            sprite_pri: 0,
            sprite_mc: 0,
            sprite_expx: 0,
            sprite_pending: 0,
            sprite_active: 0,
            sprite_halt: 0,
            sbuf: [0; 8],
            sbuf_pixel: [0; 8],
            sbuf_expx_flops: 0,
            sbuf_mc_flops: 0,
            render: [0; 8],
            pri: [0; 8],
            pixel: [0; 8],
            cregs: [0; 0x2f],
            last_color_reg: 0xff,
            last_color_value: 0,
            written_reg: 0xff,
            written_value: 0,
            ss: 0,
            sb: 0,
            ss_at: [0; MAX_CYCLES],
            sb_at: [0; MAX_CYCLES],
        };
        d.restart(rec);
        d
    }

    /// Take the colours, modes and displayed sprites of `rec` as they are at its start
    /// (a replay that begins here, or continues from another frame).
    pub fn restart(&mut self, rec: &LineRec) {
        let r = &rec.regs;
        for (i, c) in self.cregs.iter_mut().enumerate() {
            *c = if i < 16 { i as u8 } else { r[i] & 15 };
        }
        self.last_color_reg = 0xff;
        self.written_reg = 0xff;
        self.vmode11_pipe = (r[0x11] & 0x60) >> 2;
        self.vmode16_pipe = (r[0x16] & 0x10) >> 2;
        self.vmode16_pipe2 = self.vmode16_pipe;
        self.xscroll_pipe = r[0x16] & 7;
        self.sprite_pri = r[0x1b];
        self.sprite_mc = r[0x1c];
        self.sprite_expx = r[0x1d];
        self.sprite_pending = rec.spr_on;
        self.sprite_x_pipe = sprite_xs(r);
        self.pixel = [r[0x20] & 15; 8];
        self.render = [COL_D020; 8];
    }

    fn store(&mut self, reg: u8, v: u8) {
        self.regs[reg as usize] = v;
        if (0x20..0x2f).contains(&reg) {
            self.written_reg = reg;
            self.written_value = v & 15;
        }
    }

    /// Draw raster line `line` from its record: PIC_W pixels into `out` (if given); the
    /// sprite collisions found are left in `ss` and `sb`.
    pub fn line(&mut self, line: u16, rec: &LineRec, out: Option<&mut [u8]>) {
        self.line_watched(line, rec, out, &mut ());
    }

    /// `line` with somebody watching.
    pub fn line_watched<W: Watcher>(&mut self, line: u16, rec: &LineRec, mut out: Option<&mut [u8]>, watch: &mut W) {
        let (mut ss, mut sb) = (0, 0);
        self.regs = rec.regs;
        self.border = rec.border;
        let writes = &rec.writes[..rec.nw as usize];
        let mut w = 0;
        let flags = &FLAGS[self.video as usize];
        for (k, &f) in flags[..self.video.cycles_per_line() as usize].iter().enumerate() {
            while w < writes.len() && (writes[w].0 as usize) < k {
                self.store(writes[w].1, writes[w].2);
                w += 1;
            }
            let (r11, r16) = (self.regs[0x11], self.regs[0x16]);
            watch.cycle(k);
            self.border.edges(k, line, r11, r16);
            self.graphics8(f, k, rec, watch);
            self.ss = 0;
            self.sb = 0;
            self.sprites8(f, rec, watch);
            (self.ss_at[k], self.sb_at[k]) = (self.ss, self.sb);
            ss |= self.ss;
            sb |= self.sb;
            self.border8(watch);
            self.colors8(k, out.as_deref_mut(), watch);
            self.border.rows(k, line, r11);
        }
        // a write in the last cycle: the colour is resolved in the next line's draws
        while w < writes.len() {
            self.store(writes[w].1, writes[w].2);
            w += 1;
        }
        (self.ss, self.sb) = (ss, sb);
    }

    /// The collisions of raster line `line` only: `ss`, `sb` and those per cycle become what
    /// [`line`](Self::line) finds, but no colours are worked out, and nothing at all is
    /// drawn where no sprite is. (A pipeline is used for the one or the other.)
    pub fn collide(&mut self, line: u16, rec: &LineRec) {
        (self.ss, self.sb) = (0, 0);
        (self.ss_at, self.sb_at) = ([0; MAX_CYCLES], [0; MAX_CYCLES]);
        self.regs = rec.regs;
        self.border = rec.border;
        let writes = &rec.writes[..rec.nw as usize];
        let mut w = 0;
        let no_sprite = self.no_sprite(rec.spr_on_next);
        if no_sprite {
            self.sprites_take_mc(); // a write in the last cycle of the line before
        }
        // with the modes and the vertical border at rest all through the line, the
        // foreground pixels follow from the fetched bytes
        let plain = no_sprite
            || !(matches!(line, 0x33 | 0x37 | 0xf7 | 0xfb)
                || rec.border.vb != rec.border.svb
                || writes.iter().any(|w| matches!(w.1, 0x11 | 0x16)));
        let foreground = if plain && !no_sprite && !rec.border.vb { self.foreground(rec) } else { [0; MAX_CYCLES] };
        let len = self.video.cycles_per_line() as usize;
        let flags = &FLAGS[self.video as usize];
        for k in if no_sprite { len - 1..len } else { 0..len } {
            let mut moved = k == 0 || no_sprite; // the X registers, since the pipeline took them
            while w < writes.len() && (writes[w].0 as usize) < k {
                self.regs[writes[w].1 as usize] = writes[w].2;
                moved = true;
                if no_sprite && writes[w].1 == 0x1c {
                    self.sprites_take_mc(); // on the 6569 a change and one back leave a trace
                }
                w += 1;
            }
            if no_sprite {
                continue;
            }
            let f = flags[k];
            if !plain {
                let (r11, r16) = (self.regs[0x11], self.regs[0x16]);
                self.border.edges(k, line, r11, r16);
                self.graphics8(f, k, rec, &mut ());
                self.border.rows(k, line, r11);
            }
            if self.sprite_active == 0 && !f.spr_disp && !self.may_start(f.xpos) {
                self.sprites_rest(f, rec, moved);
                continue;
            }
            if plain {
                self.pri = std::array::from_fn(|i| foreground[k] >> (7 - i) & 1);
            }
            (self.ss, self.sb) = (0, 0);
            self.sprites8(f, rec, &mut ());
            (self.ss_at[k], self.sb_at[k]) = (self.ss, self.sb);
        }
        if no_sprite {
            // as a line's cycles leave them: the data of this line's fetches, sprite 2's just
            // begun (on the longest line: over)
            for n in 0..8 {
                self.sbuf[n] = self.loaded(n, rec);
            }
            self.sprite_halt = if self.video.late_sprites() == 2 { 1 << 2 } else { 0 };
            self.sprites_take_registers();
            self.sprite_x_pipe = sprite_xs(&self.regs);
        }
        if plain {
            // the graphics pipe has run empty in the right border
            (self.gbuf, self.gbuf_pixel, self.gbuf_pipe0, self.gbuf_pipe1, self.dmli) = (0, 0, 0, 0, 0);
            self.vmode11_pipe = (self.regs[0x11] & 0x60) >> 2;
            self.vmode16_pipe = (self.regs[0x16] & 0x10) >> 2;
            self.vmode16_pipe2 = self.vmode16_pipe;
        }
        while w < writes.len() {
            self.regs[writes[w].1 as usize] = writes[w].2;
            w += 1;
        }
        self.ss = self.ss_at.iter().fold(0, |m, b| m | b);
        self.sb = self.sb_at.iter().fold(0, |m, b| m | b);
    }

    /// Can no sprite show up on a line that this pipeline draws next, if it switches the
    /// sprites `on_next` on at its end?
    pub fn no_sprite(&self, on_next: u8) -> bool {
        self.sprite_active | self.sprite_pending | on_next == 0
    }

    /// Does a sprite that waits begin in the 8 pixels from `xpos` on?
    #[inline]
    fn may_start(&self, xpos: u16) -> bool {
        let mut waiting = self.sprite_pending;
        while waiting != 0 {
            if self.sprite_x_pipe[waiting.trailing_zeros() as usize] & 0x1f8 == xpos & 0x1f8 {
                return true;
            }
            waiting &= waiting - 1;
        }
        false
    }

    /// What sprite `s` gets on the line `rec`: fetched on it, or on the line before.
    #[inline]
    fn loaded(&self, s: usize, rec: &LineRec) -> u32 {
        sprite_bits(if s < self.video.late_sprites() { &rec.spr_next[s] } else { &rec.spr[s] })
    }

    /// `sprites8` of a cycle in which no sprite is drawn or begins.
    #[inline]
    fn sprites_rest(&mut self, f: Flags, rec: &LineRec, moved: bool) {
        if f.ptr != 0 {
            self.sprite_halt |= 1 << (f.ptr - 1);
        }
        if f.dma != 0 {
            let s = (f.dma - 1) as usize;
            self.sbuf[s] = self.loaded(s, rec);
            self.sprite_halt &= !(1 << s);
        }
        if moved {
            self.sprites_take_registers();
            self.sprite_x_pipe = sprite_xs(&self.regs);
        }
    }

    /// The sprites' modes for the pixels from the 7th of a cycle on.
    #[inline]
    fn sprites_take_registers(&mut self) {
        self.sprites_take_mc();
        self.sprite_pri = self.regs[0x1b];
        self.sprite_expx = self.regs[0x1d];
    }

    #[inline]
    fn sprites_take_mc(&mut self) {
        let mc = self.regs[0x1c];
        let toggled = mc ^ self.sprite_mc;
        if self.old {
            self.sbuf_mc_flops &= !toggled;
        } else {
            self.sbuf_mc_flops ^= toggled & !self.sbuf_expx_flops;
        }
        self.sprite_mc = mc;
    }

    /// The foreground pixels (those a sprite collides with) of each cycle, the leftmost in
    /// bit 7, of a line whose modes stay as they are and whose vertical border is open.
    fn foreground(&self, rec: &LineRec) -> [u8; MAX_CYCLES] {
        let (r11, r16) = (rec.regs[0x11], rec.regs[0x16]);
        let (bitmap, multi, x) = (r11 & 0x20 != 0, r16 & 0x10 != 0, (r16 & 7) as u32);
        let mut out = [0; MAX_CYCLES];
        let mut n = 0;
        for (col, &bits) in rec.gfx.iter().enumerate() {
            let color = if rec.idle & (1 << col) != 0 {
                0
            } else {
                n += 1;
                rec.colors[n - 1]
            };
            // of a multicolour pair the upper bit counts, for both its pixels
            let g = if multi && (bitmap || color & 8 != 0) { bits & 0xaa | (bits & 0xaa) >> 1 } else { bits };
            // fetched in cycle 15 + col, on the screen two cycles later
            out[col + 17] |= g >> x;
            out[col + 18] |= ((g as u16) << (8 - x)) as u8;
        }
        out
    }

    /// The collisions (sprite-sprite, sprite-background) found by the draws of cycles
    /// `from..to` of the line drawn last: the bits, and the cycle with the first.
    pub fn found(&self, from: usize, to: usize) -> ((u8, usize), (u8, usize)) {
        let to = to.min(MAX_CYCLES);
        let or = |at: &[u8; MAX_CYCLES]| {
            let part = at.get(from..to).unwrap_or(&[]);
            let first = part.iter().position(|&b| b != 0).unwrap_or(0);
            (part.iter().fold(0, |m, &b| m | b), from + first)
        };
        (or(&self.ss_at), or(&self.sb_at))
    }

    // ------------------------------------------------------------ graphics

    #[inline]
    fn graphics<W: Watcher>(&mut self, i: u8, watch: &mut W) {
        if i == self.xscroll_pipe {
            self.vbuf = self.vbuf_pipe1;
            self.cbuf = self.cbuf_pipe1;
            self.gbuf = self.gbuf_pipe1;
            self.gbuf_mc_flop = true;
            watch.taken();
        }
        let mc_or_attr = self.vmode11_pipe & 8 != 0 || self.cbuf & 8 != 0;
        if self.vmode16_pipe2 != 0 {
            if mc_or_attr {
                if self.gbuf_mc_flop {
                    self.gbuf_pixel = self.gbuf >> 6;
                }
            } else {
                self.gbuf_pixel = if self.gbuf & 0x80 != 0 { 3 } else { 0 };
            }
        } else if mc_or_attr {
            // VICE: "some kludge magic to fix $d023 glitch at MCM=0 -> 1"
            self.gbuf_pixel = if self.gbuf & 0x80 != 0 { 2 } else { 0 };
        } else {
            self.gbuf_pixel = if self.gbuf & 0x80 != 0 { 3 } else { 0 };
        }
        let px = self.gbuf_pixel;
        self.gbuf <<= 1;
        self.gbuf_mc_flop = !self.gbuf_mc_flop;

        let vmode = self.vmode11_pipe | self.vmode16_pipe;
        let cc = match COLORS[(vmode | px) as usize] {
            COL_NONE => 0,
            COL_VBUF_L => self.vbuf & 15,
            COL_VBUF_H => self.vbuf >> 4,
            COL_CBUF => self.cbuf,
            COL_CBUF_MC => self.cbuf & 7,
            COL_D02X_EXT => COL_D021 + (self.vbuf >> 6),
            c => c,
        };
        self.render[i as usize] = cc;
        watch.graphic(i as usize, vmode, px, cc);
        self.pri[i as usize] = px & 2;
    }

    fn graphics8<W: Watcher>(&mut self, f: Flags, k: usize, rec: &LineRec, watch: &mut W) {
        for i in 0..4 {
            self.graphics(i, watch);
        }
        self.vmode16_pipe = (self.regs[0x16] & 0x10) >> 2;
        let r11 = (self.regs[0x11] & 0x60) >> 2;
        if self.old {
            self.vmode11_pipe |= r11; // the 6569 switches a mode on here, off two pixels later
        }
        self.graphics(4, watch);
        self.graphics(5, watch);
        if self.old {
            self.vmode11_pipe = r11;
        }
        self.graphics(6, watch);
        if self.vmode16_pipe != 0 && self.vmode16_pipe2 == 0 {
            self.gbuf_mc_flop = false;
        }
        self.vmode16_pipe2 = self.vmode16_pipe;
        self.graphics(7, watch);
        self.vmode11_pipe = r11;

        self.vbuf_pipe1 = self.vbuf_pipe0;
        self.cbuf_pipe1 = self.cbuf_pipe0;
        self.gbuf_pipe1 = self.gbuf_pipe0;
        if f.visible && !self.border.vb {
            let col = k - 15; // the g-access of this cycle
            self.gbuf_pipe0 = rec.gfx[col];
            self.xscroll_pipe = self.regs[0x16] & 7;
            if rec.idle & (1 << col) != 0 {
                self.vbuf_pipe0 = 0;
                self.cbuf_pipe0 = 0;
                watch.piped(Some((col, None)));
            } else {
                let m = self.dmli.min(39);
                self.vbuf_pipe0 = rec.codes[m];
                self.cbuf_pipe0 = rec.colors[m];
                self.dmli += 1;
                watch.piped(Some((col, Some(m))));
            }
        } else {
            self.gbuf_pipe0 = 0;
            self.dmli = 0;
            watch.piped(None);
        }
    }

    // ------------------------------------------------------------ sprites

    #[inline]
    fn trigger<W: Watcher>(&mut self, xpos: u16, candidates: u8, watch: &mut W) {
        if candidates & self.sprite_pending == 0 {
            return;
        }
        for s in 0..8 {
            let m = 1 << s;
            if candidates & self.sprite_pending & m != 0
                && (self.sprite_active | self.sprite_halt) & m == 0
                && xpos == self.sprite_x_pipe[s]
            {
                self.sbuf_expx_flops |= m;
                self.sbuf_mc_flops |= m;
                self.sprite_active |= m;
                watch.sprite_begins(s, xpos);
            }
        }
    }

    #[inline]
    fn sprites<W: Watcher>(&mut self, i: usize, watch: &mut W) {
        if self.sprite_active == 0 {
            return;
        }
        let mut top = None;
        let mut mask = 0u8;
        let mut left = self.sprite_active;
        while left != 0 {
            let s = 7 - left.leading_zeros() as usize; // from 7 down: the last one is on top
            let m = 1 << s;
            left &= !m;
            if self.sbuf[s] == 0 && self.sbuf_pixel[s] == 0 {
                self.sprite_active &= !m;
                continue;
            }
            if self.sprite_halt & m == 0 {
                if self.sbuf_expx_flops & m != 0 {
                    if self.sprite_mc & m != 0 {
                        if self.sbuf_mc_flops & m != 0 {
                            self.sbuf_pixel[s] = ((self.sbuf[s] >> 22) & 3) as u8;
                            watch.sprite_sampled(s);
                        }
                        self.sbuf_mc_flops ^= m;
                    } else {
                        self.sbuf_pixel[s] = (((self.sbuf[s] >> 23) & 1) << 1) as u8;
                        watch.sprite_sampled(s);
                    }
                    watch.sprite_shifted(s);
                    self.sbuf[s] <<= 1; // a u32 as in VICE: bits above 23 keep the sprite active a while
                }
                if self.sprite_expx & m != 0 {
                    self.sbuf_expx_flops ^= m;
                } else {
                    self.sbuf_expx_flops |= m;
                }
            }
            if self.sbuf_pixel[s] != 0 {
                top = Some(s);
                mask |= m;
            }
        }
        if let Some(s) = top {
            let fg = self.pri[i] != 0;
            let shows = !(fg && self.sprite_pri & (1 << s) != 0);
            if shows {
                self.render[i] = match self.sbuf_pixel[s] {
                    1 => COL_D025,
                    2 => COL_D027 + s as u8,
                    _ => COL_D026,
                };
            }
            let controls = [self.sprite_pri, self.sprite_mc, self.sprite_expx];
            watch.sprites(i, mask, s, self.sbuf_pixel[s], shows.then_some(self.render[i]), controls);
            if fg {
                self.sb |= mask;
            }
        }
        if mask & mask.wrapping_sub(1) != 0 {
            self.ss |= mask;
        }
    }

    fn sprites8<W: Watcher>(&mut self, f: Flags, rec: &LineRec, watch: &mut W) {
        let dma0 = if f.ptr != 0 { 1u8 << (f.ptr - 1) } else { 0 };
        let dma2 = if f.dma != 0 { 1u8 << (f.dma - 1) } else { 0 };
        let mut candidates = 0u8;
        for (s, &x) in self.sprite_x_pipe.iter().enumerate() {
            if f.xpos & 0x1f8 == x & 0x1f8 {
                candidates |= 1 << s;
            }
        }
        let x = f.xpos;
        self.trigger(x, candidates, watch);
        self.sprites(0, watch);
        self.trigger(x + 1, candidates, watch);
        self.sprites(1, watch);
        self.sprite_active &= !dma2;
        self.trigger(x + 2, candidates, watch);
        self.sprites(2, watch);
        self.sprite_halt |= dma0;
        self.trigger(x + 3, candidates, watch);
        self.sprites(3, watch);
        if f.spr_disp {
            self.sprite_pending = rec.spr_on_next;
        }
        if f.dma != 0 {
            let s = (f.dma - 1) as usize;
            self.sbuf[s] = self.loaded(s, rec);
            watch.sprite_loaded(s);
        }
        self.trigger(x + 4, candidates, watch);
        self.sprites(4, watch);
        self.trigger(x + 5, candidates, watch);
        self.sprites(5, watch);
        if self.old {
            self.sprite_pri = self.regs[0x1b];
            self.sprite_expx = self.regs[0x1d];
        } else {
            self.sprites_take_registers();
        }
        self.trigger(x + 6, candidates, watch);
        self.sprites(6, watch);
        if self.old {
            self.sprites_take_mc();
        }
        self.sprite_halt &= !dma2;
        self.trigger(x + 7, candidates, watch);
        self.sprites(7, watch);
        self.sprite_x_pipe = sprite_xs(&self.regs);
    }

    // ------------------------------------------------------------ border and colours

    fn border8<W: Watcher>(&mut self, watch: &mut W) {
        let (state, main) = (self.border.state, self.border.main);
        if !state && !main {
            return;
        }
        if state && main {
            self.render = [COL_D020; 8];
            watch.border(0, 8, self.border.vb);
            return;
        }
        let n = if self.regs[0x16] & 8 != 0 { 8 } else { 7 };
        if state {
            self.render[..n].fill(COL_D020);
            watch.border(0, n, self.border.vb);
        }
        self.border.state = main;
        if n == 7 && main {
            self.render[7] = COL_D020;
            watch.border(7, 8, self.border.vb);
        }
    }

    fn colors8<W: Watcher>(&mut self, k: usize, mut out: Option<&mut [u8]>, watch: &mut W) {
        if self.last_color_reg != 0xff {
            self.cregs[self.last_color_reg as usize] = self.last_color_value;
        }
        watch.shown(!self.old && self.pixel[0] == self.last_color_reg);
        if self.old {
            // the 6569 looks a colour up seven pixels later: the first pixel shown was
            // looked up by the draw before
            for i in 0..8 {
                let next = (i + 1) & 7;
                self.pixel[next] = self.cregs[self.pixel[next] as usize];
                if let Some(out) = &mut out
                    && (14..62).contains(&k)
                {
                    out[(k - 14) * 8 + i] = self.pixel[i];
                }
                self.pixel[i] = self.render[i];
            }
            self.last_color_reg = std::mem::replace(&mut self.written_reg, 0xff);
            self.last_color_value = self.written_value;
            return;
        }
        for i in 0..8 {
            // the 8565's grey dot: the first pixel after a colour register write
            self.pixel[i] = if i == 0 && self.pixel[0] == self.last_color_reg {
                0x0f
            } else {
                self.cregs[self.pixel[i] as usize]
            };
        }
        if let Some(out) = out
            && (14..62).contains(&k)
        {
            out[(k - 14) * 8..(k - 13) * 8].copy_from_slice(&self.pixel);
        }
        self.pixel = self.render;
        self.last_color_reg = std::mem::replace(&mut self.written_reg, 0xff);
        self.last_color_value = self.written_value;
    }
}

/// The 24 pixels of a sprite's line.
fn sprite_bits(d: &[u8; 3]) -> u32 {
    (d[0] as u32) << 16 | (d[1] as u32) << 8 | d[2] as u32
}

fn sprite_xs(r: &[u8; 0x2f]) -> [u16; 8] {
    std::array::from_fn(|s| r[2 * s] as u16 | ((r[0x10] >> s) as u16 & 1) << 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cycle_table_is_vices() {
        let f = |k| flags_of(k, Video::Pal);
        assert_eq!((f(0).xpos, f(12).xpos, f(13).xpos, f(62).xpos), (0x190, 0x1f0, 0, 0x188));
        assert!(!f(13).visible && f(14).visible && f(53).visible && !f(54).visible);
        // sprite 0: pointer in the chip's cycle 58, data in 59; sprite 3: cycles 1 and 2
        assert_eq!((f(57).ptr, f(58).dma, f(0).ptr, f(1).dma), (1, 1, 4, 4));
        assert_eq!((f(61).ptr, f(62).dma, f(8).ptr, f(9).dma), (3, 3, 8, 8));
        assert!(f(57).spr_disp);
    }

    #[test]
    fn the_ntsc_cycle_tables_are_vices() {
        let f = |k| flags_of(k, Video::Ntsc);
        assert_eq!((f(0).xpos, f(12).xpos, f(13).xpos), (0x198, 0x1f8, 0));
        assert_eq!((f(61).xpos, f(62).xpos, f(63).xpos, f(64).xpos), (0x180, 0x180, 0x188, 0x190));
        assert_eq!((f(58).ptr, f(59).dma, f(64).ptr, f(0).dma, f(7).ptr, f(8).dma), (1, 1, 4, 4, 8, 8));
        assert!(f(58).spr_disp && !f(57).spr_disp);
        let f = |k| flags_of(k, Video::OldNtsc);
        assert_eq!((f(0).xpos, f(13).xpos, f(62).xpos, f(63).xpos), (0x198, 0, 0x188, 0x190));
        assert_eq!((f(58).ptr, f(63).dma, f(0).ptr, f(1).dma, f(8).ptr, f(9).dma), (1, 3, 4, 4, 8, 8));
        assert!(f(57).spr_disp && !f(58).spr_disp);
        // the draws look one cycle back
        for (v, t) in [Video::Pal, Video::OldNtsc, Video::Ntsc].iter().zip(&FLAGS) {
            let n = v.cycles_per_line() as usize;
            assert_eq!((t[0].xpos, t[n - 1].xpos), (flags_of(n - 1, *v).xpos, flags_of(n - 2, *v).xpos));
        }
    }

    /// Numbers from a seed (xorshift).
    struct Rand(u64);

    impl Rand {
        fn to(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) % n
        }
    }

    /// Lines as they follow each other, most of them like a game's, some with writes in
    /// the middle, open borders, idle fetches, sprites in the borders.
    fn random_line(r: &mut Rand, before: &LineRec, line: u16, len: u64) -> LineRec {
        let mut rec = *before;
        rec.nw = 0;
        for &(_, reg, v) in &before.writes[..before.nw as usize] {
            rec.regs[reg as usize] = v;
        }
        rec.border = Border::after_line(line.wrapping_sub(1), before, len as usize);
        rec.spr_on = before.spr_on_next;
        if r.to(6) == 0 {
            rec.regs[r.to(0x2f) as usize] = r.to(256) as u8;
        }
        if r.to(40) == 0 {
            rec.regs[0x11] = 0x18 | r.to(8) as u8 | (r.to(4) as u8) << 5;
            rec.regs[0x16] = r.to(32) as u8;
        }
        if r.to(30) == 0 {
            rec.border = [Border::CLOSED, Border { vb: false, svb: false, main: true, state: true }][r.to(2) as usize];
        }
        if r.to(5) == 0 {
            let mut k = r.to(20);
            while k < len {
                let reg = match r.to(4) {
                    0 => 0x11 + 5 * r.to(2),
                    1 => 0x1b + r.to(3),
                    _ => r.to(0x2f),
                };
                rec.write(k, reg as u8, r.to(256) as u8);
                k += 1 + r.to(20);
            }
        }
        for i in 0..40 {
            if r.to(3) == 0 {
                rec.gfx[i] = r.to(256) as u8;
                rec.colors[i] = r.to(16) as u8;
            }
        }
        rec.idle = if r.to(4) == 0 { r.to(1 << 40) } else { 0 };
        for n in 0..8 {
            rec.spr[n] = before.spr_next[n];
            rec.spr_next[n] = std::array::from_fn(|_| if r.to(3) == 0 { 0 } else { r.to(256) as u8 });
        }
        rec.spr_on_next = match r.to(8) {
            0 => r.to(256) as u8,
            1 | 2 => 0,
            _ => rec.spr_on,
        };
        rec
    }

    #[test]
    fn collisions_alone_are_those_of_the_picture() {
        let (mut found, mut none) = ([0u32; 2], 0u32);
        for seed in 1..=120u64 {
            let old = seed % 60 > 40;
            let video = [Video::Pal, Video::Ntsc, Video::OldNtsc, Video::Pal][seed as usize / 31];
            let mut r = Rand(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let mut rec = EMPTY_LINE;
            rec.regs = std::array::from_fn(|i| if i < 16 { r.to(256) as u8 } else { 0 });
            (rec.regs[0x11], rec.regs[0x16]) = (0x1b, 8);
            let (mut slow, mut fast) = (Draw::new(&rec, old, video), Draw::new(&rec, old, video));
            for n in 0..2 * 312u16 {
                let line = n % 312;
                rec = random_line(&mut r, &rec, line, video.cycles_per_line());
                none += fast.no_sprite(rec.spr_on_next) as u32;
                slow.line(line, &rec, None);
                fast.collide(line, &rec);
                assert_eq!((slow.ss, slow.sb), (fast.ss, fast.sb), "seed {seed} line {n}");
                assert_eq!((slow.ss_at, slow.sb_at), (fast.ss_at, fast.sb_at), "seed {seed} line {n}");
                // and what the next line takes over (the border comes with its record)
                let sprites = |d: &Draw| {
                    let bits = (d.sprite_active, d.sprite_pending, d.sprite_halt, d.sbuf_expx_flops, d.sbuf_mc_flops);
                    (d.regs, bits, d.sprite_mc, d.sprite_pri, d.sprite_expx, d.sprite_x_pipe, d.sbuf)
                };
                assert_eq!(sprites(&slow), sprites(&fast), "seed {seed} line {n}");
                let modes = |d: &Draw| (d.vmode11_pipe, d.vmode16_pipe, d.vmode16_pipe2, d.gbuf, d.gbuf_pipe0, d.gbuf_pipe1);
                assert_eq!(modes(&slow), modes(&fast), "seed {seed} line {n}");
                found[0] += (fast.ss != 0) as u32;
                found[1] += (fast.sb != 0) as u32;
            }
        }
        // it was no test of nothing
        assert!(found[0] > 1000 && found[1] > 1000 && none > 1000, "{found:?} {none}");
    }

    #[test]
    fn an_open_line_has_its_border_where_csel_says() {
        let mut rec = EMPTY_LINE;
        rec.border = Border { vb: false, svb: false, main: true, state: true };
        rec.regs[0x11] = 0x1b;
        rec.regs[0x20] = 2;
        rec.regs[0x21] = 6;
        for (csel, first, last) in [(8, 32, 351), (0, 39, 342)] {
            rec.regs[0x16] = csel;
            let mut out = [0u8; 384];
            let mut d = Draw::new(&rec, false, Video::Pal);
            d.line(100, &rec, Some(&mut out));
            d.line(100, &rec, Some(&mut out));
            let inside: Vec<usize> = (0..384).filter(|&p| out[p] == 6).collect();
            assert_eq!((inside[0], *inside.last().unwrap(), inside.len()), (first, last, last - first + 1));
        }
    }
}
