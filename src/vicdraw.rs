//! The VIC-II's picture, cycle by cycle: a port of the draw pipeline of VICE 3.10's x64sc
//! (`src/viciisc/vicii-draw-cycle.c`, GPL-2.0-or-later, by Daniel Kahlin and the VICE team)
//! for the 8565, VICE's default chip (no colour latency, the grey dot).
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

/// Most register writes one line can have: one per cycle.
pub(crate) const MAX_WRITES: usize = 63;

/// The VIC's border flip-flops: vertical (and the one it is set from at the left edge), main,
/// and the state the border unit draws with (the main flip-flop of the cycle before).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Border {
    pub vb: bool,
    pub svb: bool,
    pub main: bool,
    pub state: bool,
}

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

    /// The flip-flops after all 63 cycles of `line` (the next line starts with them).
    pub fn after_line(line: u16, rec: &LineRec) -> Border {
        let mut b = rec.border;
        let (mut r11, mut r16) = (rec.regs[0x11], rec.regs[0x16]);
        let mut w = 0;
        let writes = &rec.writes[..rec.nw as usize];
        for k in 0..63 {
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
    gfx: [0; 40],
    idle: 0,
    border: Border::CLOSED,
    spr_on: 0,
    spr: [[0; 3]; 8],
    spr_next: [[0; 3]; 8],
    spr_on_next: 0,
};

impl LineRec {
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

/// What the draw of a cycle knows about the cycle before it (VICE's cycle table, PAL).
#[derive(Clone, Copy)]
struct Flags {
    xpos: u16,
    visible: bool,
    /// Sprite pointer fetch (and first data byte) / second and third data byte: sprite + 1.
    ptr: u8,
    dma: u8,
    spr_disp: bool,
}

const fn flags_of(k: usize) -> Flags {
    let c = k + 1; // the chip's cycle
    let xpos = if c <= 13 { 0x190 + 8 * (c - 1) } else { 8 * (c - 14) };
    // sprite n: pointer in cycle 57 + 2n (0-based, wrapping at 63), data in the next one
    let mut ptr = 0;
    let mut dma = 0;
    let mut n = 0;
    while n < 8 {
        let p = (57 + 2 * n) % 63;
        if k == p {
            ptr = n as u8 + 1;
        }
        if k == (p + 1) % 63 {
            dma = n as u8 + 1;
        }
        n += 1;
    }
    Flags { xpos: xpos as u16, visible: k >= 14 && k <= 53, ptr, dma, spr_disp: k == 57 }
}

const FLAGS: [Flags; 63] = {
    let mut t = [Flags { xpos: 0, visible: false, ptr: 0, dma: 0, spr_disp: false }; 63];
    let mut k = 0;
    while k < 63 {
        t[k] = flags_of(k);
        k += 1;
    }
    t
};

/// The draw pipeline's state (VICE's statics in vicii-draw-cycle.c).
#[derive(Clone)]
pub(crate) struct Draw {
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
    ss_at: [u8; 63],
    sb_at: [u8; 63],
}

impl Draw {
    /// A pipeline that starts with the line `rec` (its colours, displayed sprites, modes).
    pub fn new(rec: &LineRec) -> Self {
        let mut d = Draw {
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
            ss_at: [0; 63],
            sb_at: [0; 63],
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
    pub fn line(&mut self, line: u16, rec: &LineRec, mut out: Option<&mut [u8]>) {
        let (mut ss, mut sb) = (0, 0);
        self.regs = rec.regs;
        self.border = rec.border;
        let writes = &rec.writes[..rec.nw as usize];
        let mut w = 0;
        for k in 0..63 {
            while w < writes.len() && (writes[w].0 as usize) < k {
                self.store(writes[w].1, writes[w].2);
                w += 1;
            }
            let (r11, r16) = (self.regs[0x11], self.regs[0x16]);
            self.border.edges(k, line, r11, r16);
            let f = FLAGS[(k + 62) % 63];
            self.graphics8(f, k, rec);
            self.ss = 0;
            self.sb = 0;
            self.sprites8(f, rec);
            (self.ss_at[k], self.sb_at[k]) = (self.ss, self.sb);
            ss |= self.ss;
            sb |= self.sb;
            self.border8();
            self.colors8(k, out.as_deref_mut());
            self.border.rows(k, line, r11);
        }
        // a write in the last cycle: the colour is resolved in the next line's draws
        while w < writes.len() {
            self.store(writes[w].1, writes[w].2);
            w += 1;
        }
        (self.ss, self.sb) = (ss, sb);
    }

    /// The collisions (sprite-sprite, sprite-background) found by the draws of cycles
    /// `from..to` of the line drawn last.
    pub fn found(&self, from: usize, to: usize) -> (u8, u8) {
        let to = to.min(63);
        let or = |at: &[u8; 63]| at.get(from..to).map_or(0, |a| a.iter().fold(0, |m, &b| m | b));
        (or(&self.ss_at), or(&self.sb_at))
    }

    // ------------------------------------------------------------ graphics

    #[inline]
    fn graphics(&mut self, i: u8) {
        if i == self.xscroll_pipe {
            self.vbuf = self.vbuf_pipe1;
            self.cbuf = self.cbuf_pipe1;
            self.gbuf = self.gbuf_pipe1;
            self.gbuf_mc_flop = true;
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
        self.pri[i as usize] = px & 2;
    }

    fn graphics8(&mut self, f: Flags, k: usize, rec: &LineRec) {
        for i in 0..4 {
            self.graphics(i);
        }
        self.vmode16_pipe = (self.regs[0x16] & 0x10) >> 2;
        self.graphics(4);
        self.graphics(5);
        self.graphics(6);
        if self.vmode16_pipe != 0 && self.vmode16_pipe2 == 0 {
            self.gbuf_mc_flop = false;
        }
        self.vmode16_pipe2 = self.vmode16_pipe;
        self.graphics(7);
        self.vmode11_pipe = (self.regs[0x11] & 0x60) >> 2;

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
            } else {
                let m = self.dmli.min(39);
                self.vbuf_pipe0 = rec.codes[m];
                self.cbuf_pipe0 = rec.colors[m];
                self.dmli += 1;
            }
        } else {
            self.gbuf_pipe0 = 0;
            self.dmli = 0;
        }
    }

    // ------------------------------------------------------------ sprites

    #[inline]
    fn trigger(&mut self, xpos: u16, candidates: u8) {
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
            }
        }
    }

    #[inline]
    fn sprites(&mut self, i: usize) {
        if self.sprite_active == 0 {
            return;
        }
        let mut top = None;
        let mut mask = 0u8;
        for s in (0..8).rev() {
            let m = 1 << s;
            if self.sprite_active & m == 0 {
                continue;
            }
            if self.sbuf[s] == 0 && self.sbuf_pixel[s] == 0 {
                self.sprite_active &= !m;
                continue;
            }
            if self.sprite_halt & m == 0 {
                if self.sbuf_expx_flops & m != 0 {
                    if self.sprite_mc & m != 0 {
                        if self.sbuf_mc_flops & m != 0 {
                            self.sbuf_pixel[s] = ((self.sbuf[s] >> 22) & 3) as u8;
                        }
                        self.sbuf_mc_flops ^= m;
                    } else {
                        self.sbuf_pixel[s] = (((self.sbuf[s] >> 23) & 1) << 1) as u8;
                    }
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
            if !(fg && self.sprite_pri & (1 << s) != 0) {
                self.render[i] = match self.sbuf_pixel[s] {
                    1 => COL_D025,
                    2 => COL_D027 + s as u8,
                    _ => COL_D026,
                };
            }
            if fg {
                self.sb |= mask;
            }
        }
        if mask & mask.wrapping_sub(1) != 0 {
            self.ss |= mask;
        }
    }

    fn sprites8(&mut self, f: Flags, rec: &LineRec) {
        let dma0 = if f.ptr != 0 { 1u8 << (f.ptr - 1) } else { 0 };
        let dma2 = if f.dma != 0 { 1u8 << (f.dma - 1) } else { 0 };
        let mut candidates = 0u8;
        for (s, &x) in self.sprite_x_pipe.iter().enumerate() {
            if f.xpos & 0x1f8 == x & 0x1f8 {
                candidates |= 1 << s;
            }
        }
        let x = f.xpos;
        self.trigger(x, candidates);
        self.sprites(0);
        self.trigger(x + 1, candidates);
        self.sprites(1);
        self.sprite_active &= !dma2;
        self.trigger(x + 2, candidates);
        self.sprites(2);
        self.sprite_halt |= dma0;
        self.trigger(x + 3, candidates);
        self.sprites(3);
        if f.spr_disp {
            self.sprite_pending = rec.spr_on_next;
        }
        if f.dma != 0 {
            let s = (f.dma - 1) as usize;
            let d = if s < 2 { rec.spr_next[s] } else { rec.spr[s] };
            self.sbuf[s] = (d[0] as u32) << 16 | (d[1] as u32) << 8 | d[2] as u32;
        }
        self.trigger(x + 4, candidates);
        self.sprites(4);
        self.trigger(x + 5, candidates);
        self.sprites(5);
        let mc = self.regs[0x1c];
        self.sbuf_mc_flops ^= (mc ^ self.sprite_mc) & !self.sbuf_expx_flops;
        self.sprite_mc = mc;
        self.sprite_pri = self.regs[0x1b];
        self.sprite_expx = self.regs[0x1d];
        self.trigger(x + 6, candidates);
        self.sprites(6);
        self.sprite_halt &= !dma2;
        self.trigger(x + 7, candidates);
        self.sprites(7);
        self.sprite_x_pipe = sprite_xs(&self.regs);
    }

    // ------------------------------------------------------------ border and colours

    fn border8(&mut self) {
        let (state, main) = (self.border.state, self.border.main);
        if !state && !main {
            return;
        }
        if state && main {
            self.render = [COL_D020; 8];
            return;
        }
        let n = if self.regs[0x16] & 8 != 0 { 8 } else { 7 };
        if state {
            self.render[..n].fill(COL_D020);
        }
        self.border.state = main;
        if n == 7 && main {
            self.render[7] = COL_D020;
        }
    }

    fn colors8(&mut self, k: usize, out: Option<&mut [u8]>) {
        if self.last_color_reg != 0xff {
            self.cregs[self.last_color_reg as usize] = self.last_color_value;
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

fn sprite_xs(r: &[u8; 0x2f]) -> [u16; 8] {
    std::array::from_fn(|s| r[2 * s] as u16 | ((r[0x10] >> s) as u16 & 1) << 8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cycle_table_is_vices() {
        assert_eq!((FLAGS[0].xpos, FLAGS[12].xpos, FLAGS[13].xpos, FLAGS[62].xpos), (0x190, 0x1f0, 0, 0x188));
        assert!(!FLAGS[13].visible && FLAGS[14].visible && FLAGS[53].visible && !FLAGS[54].visible);
        // sprite 0: pointer in the chip's cycle 58, data in 59; sprite 3: cycles 1 and 2
        assert_eq!((FLAGS[57].ptr, FLAGS[58].dma, FLAGS[0].ptr, FLAGS[1].dma), (1, 1, 4, 4));
        assert_eq!((FLAGS[61].ptr, FLAGS[62].dma, FLAGS[8].ptr, FLAGS[9].dma), (3, 3, 8, 8));
        assert!(FLAGS[57].spr_disp);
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
            let mut d = Draw::new(&rec);
            d.line(100, &rec, Some(&mut out));
            d.line(100, &rec, Some(&mut out));
            let inside: Vec<usize> = (0..384).filter(|&p| out[p] == 6).collect();
            assert_eq!((inside[0], *inside.last().unwrap(), inside.len()), (first, last, last - first + 1));
        }
    }
}
