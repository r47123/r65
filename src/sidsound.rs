//! The SID's analogue side as VICE 3.10 computes it: reSID 1.0 with VICE's "new 8580
//! filter" (on by default since 2020), the external filter of the C64 board, and reSID's
//! resampling to 44.1 kHz ("resampling", VICE's default; passband 90 %, gain 0.97).
//!
//! Ported from reSID (VICE's copy: `vice/src/resid/` filter8580new.{h,cc}, dac.cc,
//! extfilt.{h,cc}, voice.cc, spline.h, sid.cc), Copyright (C) 2010 Dag Lem and VICE's
//! authors, GPL-2.0-or-later. This file is a derivative of that work (see NOTICE).
//!
//! Integer arithmetic is kept as reSID does it, wrapping where C++ wraps (unsigned) or
//! where its `int` overflow would wrap in practice. The tables are built from reSID's
//! measured op-amp curves at the first use of a chip model (some 100 ms).
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

use std::sync::OnceLock;

use crate::sid::Model;

// ---------------------------------------------------------------------------
// DACs (dac.cc)

/// reSID's R-2R ladder DAC: `bits` wide, 2R/R ratio, terminated (8580) or not (6581).
fn build_dac_table(bits: usize, r2_div_r: f64, term: bool) -> Vec<u16> {
    let leakage = if term { 0.0035 } else { 0.0075 };
    let mut vbit = [0f64; 12];
    for (set_bit, vb) in vbit.iter_mut().enumerate().take(bits) {
        let mut vn = 1.0;
        let r = 1.0;
        let r2 = r2_div_r * r;
        let mut rn = if term { r2 } else { f64::INFINITY };
        let mut bit = 0;
        while bit < set_bit {
            if rn == f64::INFINITY {
                rn = r + r2;
            } else {
                rn = r + r2 * rn / (r2 + rn);
            }
            bit += 1;
        }
        if rn == f64::INFINITY {
            rn = r2;
        } else {
            rn = r2 * rn / (r2 + rn);
            vn = vn * rn / r2;
        }
        bit += 1;
        while bit < bits {
            rn += r;
            let i = vn / rn;
            rn = r2 * rn / (r2 + rn);
            vn = rn * i;
            bit += 1;
        }
        *vb = vn;
    }
    (0..1usize << bits)
        .map(|i| {
            let mut x = i;
            let mut vo = 0.0;
            for vb in vbit.iter().take(bits) {
                vo += (if x & 1 != 0 { 1.0 } else { leakage }) * vb;
                x >>= 1;
            }
            (((1u32 << bits) - 1) as f64 * vo + 0.5) as u16
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Splines (spline.h): forward differences, as reSID builds them

fn cubic_coefficients(x1: f64, y1: f64, x2: f64, y2: f64, k1: f64, k2: f64) -> (f64, f64, f64, f64) {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let a = ((k1 + k2) - 2.0 * dy / dx) / (dx * dx);
    let b = ((k2 - k1) / dx - 3.0 * (x1 + x2) * a) / 2.0;
    let c = k1 - (3.0 * x1 * a + 2.0 * b) * x1;
    let d = y1 - ((x1 * a + b) * x1 + c) * x1;
    (a, b, c, d)
}

fn plot(f: &mut [u32], x: f64, y: f64) {
    let y = if y < 0.0 { 0.0 } else { y };
    f[x as i32 as usize] = (y + 0.5) as u32;
}

#[allow(clippy::too_many_arguments)]
fn interpolate_segment(x1: f64, y1: f64, x2: f64, y2: f64, k1: f64, k2: f64, f: &mut [u32], res: f64) {
    let (a, b, c, d) = cubic_coefficients(x1, y1, x2, y2, k1, k2);
    let mut y = ((a * x1 + b) * x1 + c) * x1 + d;
    let mut dy = (3.0 * a * (x1 + res) + 2.0 * b) * x1 * res + ((a * res + b) * res + c) * res;
    let mut d2y = (6.0 * a * (x1 + res) + 2.0 * b) * res * res;
    let d3y = 6.0 * a * res * res * res;
    let mut x = x1;
    while x <= x2 {
        plot(f, x, y);
        y += dy;
        dy += d2y;
        d2y += d3y;
        x += res;
    }
}

/// reSID's `interpolate(p0, pn, plot, res)`: `pts[..n]`, the last point (`pn`) repeated.
fn interpolate(pts: &[[f64; 2]], f: &mut [u32], res: f64) {
    let pn = pts.len() - 1;
    let (x, y) = (|i: usize| pts[i][0], |i: usize| pts[i][1]);
    let (mut p0, mut p1, mut p2, mut p3) = (0, 1, 2, 3);
    while p2 != pn {
        if x(p1) != x(p2) {
            let (k1, k2);
            if x(p0) == x(p1) && x(p2) == x(p3) {
                k1 = (y(p2) - y(p1)) / (x(p2) - x(p1));
                k2 = k1;
            } else if x(p0) == x(p1) {
                k2 = (y(p3) - y(p1)) / (x(p3) - x(p1));
                k1 = (3.0 * (y(p2) - y(p1)) / (x(p2) - x(p1)) - k2) / 2.0;
            } else if x(p2) == x(p3) {
                k1 = (y(p2) - y(p0)) / (x(p2) - x(p0));
                k2 = (3.0 * (y(p2) - y(p1)) / (x(p2) - x(p1)) - k1) / 2.0;
            } else {
                k1 = (y(p2) - y(p0)) / (x(p2) - x(p0));
                k2 = (y(p3) - y(p1)) / (x(p3) - x(p1));
            }
            interpolate_segment(x(p1), y(p1), x(p2), y(p2), k1, k2, f, res);
        }
        p0 += 1;
        p1 += 1;
        p2 += 1;
        p3 += 1;
    }
}

// ---------------------------------------------------------------------------
// Filter tables (filter8580new.cc)

/// Op-amp transfer function of the 6581 (measured on a MOS 6581R4AR 0687 14).
const OPAMP_6581: [[f64; 2]; 35] = [
    [0.81, 10.31],
    [0.81, 10.31],
    [2.40, 10.31],
    [2.60, 10.30],
    [2.70, 10.29],
    [2.80, 10.26],
    [2.90, 10.17],
    [3.00, 10.04],
    [3.10, 9.83],
    [3.20, 9.58],
    [3.30, 9.32],
    [3.50, 8.69],
    [3.70, 8.00],
    [4.00, 6.89],
    [4.40, 5.21],
    [4.54, 4.54],
    [4.60, 4.19],
    [4.80, 3.00],
    [4.90, 2.30],
    [4.95, 2.03],
    [5.00, 1.88],
    [5.05, 1.77],
    [5.10, 1.69],
    [5.20, 1.58],
    [5.40, 1.44],
    [5.60, 1.33],
    [5.80, 1.26],
    [6.00, 1.21],
    [6.40, 1.12],
    [7.00, 1.02],
    [7.50, 0.97],
    [8.50, 0.89],
    [10.00, 0.81],
    [10.31, 0.81],
    [10.31, 0.81],
];

/// Op-amp transfer function of the 8580 (measured on a CSG 8580R5 1690 25).
const OPAMP_8580: [[f64; 2]; 23] = [
    [1.30, 8.91],
    [1.30, 8.91],
    [4.76, 8.91],
    [4.77, 8.90],
    [4.78, 8.88],
    [4.785, 8.86],
    [4.79, 8.80],
    [4.795, 8.60],
    [4.80, 8.25],
    [4.805, 7.50],
    [4.81, 6.10],
    [4.815, 4.05],
    [4.82, 2.27],
    [4.825, 1.65],
    [4.83, 1.55],
    [4.84, 1.47],
    [4.85, 1.43],
    [4.87, 1.37],
    [4.90, 1.34],
    [5.00, 1.30],
    [5.10, 1.30],
    [8.91, 1.30],
    [8.91, 1.30],
];

/// 8580 resonance gains (Rf|Rx)/Ry for $D417 bits 4-7.
fn res_gain(n: usize) -> f64 {
    const G: [f64; 16] = [
        1.4 / 1.0,
        ((1.4 * 15.3) / (1.4 + 15.3)) / 1.0,
        ((1.4 * 7.3) / (1.4 + 7.3)) / 1.0,
        ((1.4 * 4.7) / (1.4 + 4.7)) / 1.0,
        1.0, // 1.4 / 1.4
        ((1.4 * 15.3) / (1.4 + 15.3)) / 1.4,
        ((1.4 * 7.3) / (1.4 + 7.3)) / 1.4,
        ((1.4 * 4.7) / (1.4 + 4.7)) / 1.4,
        1.4 / 2.0,
        ((1.4 * 15.3) / (1.4 + 15.3)) / 2.0,
        ((1.4 * 7.3) / (1.4 + 7.3)) / 2.0,
        ((1.4 * 4.7) / (1.4 + 4.7)) / 2.0,
        1.4 / 2.8,
        ((1.4 * 15.3) / (1.4 + 15.3)) / 2.8,
        ((1.4 * 7.3) / (1.4 + 7.3)) / 2.8,
        ((1.4 * 4.7) / (1.4 + 4.7)) / 2.8,
    ];
    G[n]
}

struct Init {
    opamp: &'static [[f64; 2]],
    voice_voltage_range: f64,
    voice_dc_voltage: f64,
    c: f64,
    vdd: f64,
    vth: f64,
    ut: f64,
    k: f64,
    ucox: f64,
    wl_vcr: f64,
    wl_snake: f64,
    dac_zero: f64,
    dac_scale: f64,
    dac_2r_div_r: f64,
    dac_term: bool,
}

const INIT: [Init; 2] = [
    Init {
        opamp: &OPAMP_6581,
        voice_voltage_range: 1.5,
        voice_dc_voltage: 5.075,
        c: 470e-12,
        vdd: 12.18,
        vth: 1.31,
        ut: 26.0e-3,
        k: 1.0,
        ucox: 20e-6,
        wl_vcr: 9.0 / 1.0,
        wl_snake: 1.0 / 115.0,
        dac_zero: 6.65,
        dac_scale: 2.63,
        dac_2r_div_r: 2.20,
        dac_term: false,
    },
    Init {
        opamp: &OPAMP_8580,
        voice_voltage_range: 0.24,
        voice_dc_voltage: 4.7975,
        c: 22e-9,
        vdd: 9.09,
        vth: 0.80,
        ut: 26.0e-3,
        k: 1.0,
        ucox: 100e-6,
        wl_vcr: 0.0,
        wl_snake: 0.0,
        dac_zero: 0.0,
        dac_scale: 0.0,
        dac_2r_div_r: 2.00,
        dac_term: true,
    },
];

/// The 4.75 V virtual ground of the 8580.
const VREF: f64 = 4.7975;

#[derive(Clone, Copy, Default)]
struct Opamp {
    vx: u16,
    dvx: i16,
}

const fn summer_offset(i: usize) -> usize {
    if i == 0 { 0 } else { summer_offset(i - 1) + ((2 + i - 1) << 16) }
}
const fn mixer_offset(i: usize) -> usize {
    match i {
        0 => 0,
        1 => 1,
        _ => mixer_offset(i - 1) + ((i - 1) << 16),
    }
}
const SUMMER: [usize; 6] = [
    summer_offset(0),
    summer_offset(1),
    summer_offset(2),
    summer_offset(3),
    summer_offset(4),
    summer_offset(5),
];
const MIXER: [usize; 9] = [
    mixer_offset(0),
    mixer_offset(1),
    mixer_offset(2),
    mixer_offset(3),
    mixer_offset(4),
    mixer_offset(5),
    mixer_offset(6),
    mixer_offset(7),
    mixer_offset(8),
];

/// One chip's tables (reSID's `model_filter_t` plus the model-wide statics it needs).
#[derive(Clone)]
pub struct Tables {
    kvddt: i32,
    voice_scale_s14: i32,
    voice_dc: i32,
    filter_gain: i32,
    vo_n16: f64,
    opamp_rev: Vec<u16>,
    summer: Vec<u16>,
    gain: Vec<u16>,      // 16 x 65536
    resonance: Vec<u16>, // 16 x 65536
    mixer: Vec<u16>,
    f0_dac: Vec<u16>,
    // 6581
    vcr_kvg: Vec<u16>,
    vcr_n_ids_term: Vec<u16>,
    n_snake: i32,
    // 8580
    n_param: i32,
    /// The waveform (12 bits) and envelope (8 bits) DACs.
    wave_dac: Vec<u16>,
    env_dac: Vec<u16>,
    wave_zero: i32,
}

/// reSID's `solve_gain_d`: the op-amp gain stage's output for input `vi`, Newton-Raphson
/// with bisection, starting from (and updating) `x`.
fn solve_gain_d(opamp: &[Opamp], n: f64, vi: i32, x: &mut i32, ak0: i32, bk0: i32, kvddt: i32) -> u16 {
    let (mut ak, mut bk) = (ak0, bk0);
    let a = n + 1.0;
    let b = kvddt;
    let b_vi = if b > vi { (b - vi) as f64 } else { 0.0 };
    let c = n * (b_vi * b_vi);
    loop {
        let xk = *x;
        let vx = opamp[*x as usize].vx as i32;
        let dvx = opamp[*x as usize].dvx as i32;
        let mut vo = vx + (*x << 1) - (1 << 16);
        vo = vo.clamp(0, (1 << 16) - 1);
        let b_vx = if b > vx { (b - vx) as f64 } else { 0.0 };
        let b_vo = if b > vo { (b - vo) as f64 } else { 0.0 };
        let f = a * (b_vx * b_vx) - c - (b_vo * b_vo);
        let df = 2.0 * (b_vo - a * b_vx) * dvx as f64;
        if df != 0.0 {
            *x -= ((1 << 11) as f64 * f / df) as i32;
        }
        if *x == xk {
            return vo as u16;
        }
        if f < 0.0 {
            ak = xk;
        } else {
            bk = xk;
        }
        if *x <= ak || *x >= bk {
            *x = (ak + bk) >> 1;
            if *x == ak {
                return vo as u16;
            }
        }
    }
}

impl Tables {
    /// The tables of chip `m` (0 = 6581, 1 = 8580), built as reSID's `Filter()` does.
    fn build(m: usize) -> Tables {
        // reSID builds both chips in one loop with one scratch table of op-amp voltages:
        // for the 8580, entries the 6581's pass wrote and its own does not stay.
        let mut voltages = vec![0u32; 1 << 16];
        let mut opamp = vec![Opamp::default(); 1 << 16];
        let mut t = None;
        let mut tmp_n_param = [0f64; 2];
        for mm in 0..=m {
            let fi = &INIT[mm];
            let size = fi.opamp.len();
            let vmin = fi.opamp[0][0];
            let opamp_max = fi.opamp[0][1];
            let kvddt = fi.k * (fi.vdd - fi.vth);
            let vmax = if kvddt < opamp_max { opamp_max } else { kvddt };
            let denorm = vmax - vmin;
            let norm = 1.0 / denorm;
            let n16 = norm * ((1u32 << 16) - 1) as f64;
            let n30 = norm * ((1u32 << 30) - 1) as f64;
            let n31 = norm * ((1u32 << 31) - 1) as f64;
            let scale_factor = if mm == 0 { 0.93 } else { 1.0 };
            let filter_gain = (scale_factor * (1 << 12) as f64) as i32;
            let n14 = norm * (1u32 << 14) as f64;
            let voice_scale_s14 = (n14 * fi.voice_voltage_range) as i32;
            let voice_dc = (n16 * (fi.voice_dc_voltage - vmin)) as i32;
            let kvddt_i = (n16 * (kvddt - vmin) + 0.5) as i32;
            tmp_n_param[mm] = denorm * (1 << 13) as f64 * ((fi.ucox / 2.0) * 1.0e-6 / fi.c);

            let mut scaled = vec![[0f64; 2]; size];
            for i in 0..size {
                let s = &mut scaled[size - 1 - i];
                s[0] = n16 * (fi.opamp[i][1] - fi.opamp[i][0]) / 2.0;
                s[0] += (1 << 15) as f64;
                s[1] = n31 * (fi.opamp[i][0] - vmin);
            }
            if scaled[size - 1][0] > 65535.0 {
                scaled[size - 1][0] = 65535.0;
                scaled[size - 2][0] = 65535.0;
            }
            interpolate(&scaled, &mut voltages, 1.0);
            if mm < m {
                continue; // only the scratch table of this chip is needed
            }
            let ak = (scaled[0][0] + 0.5) as i32;
            let bk = (scaled[size - 1][0] + 0.5) as i32;
            let mut j = 0usize;
            while (j as i32) < ak {
                opamp[j] = Opamp::default();
                j += 1;
            }
            let mut f = voltages[j];
            while (j as i32) < bk {
                let fp = f;
                f = voltages[j];
                let df = f.wrapping_sub(fp) as i32;
                opamp[j].vx = if f > (0xffff << 15) { 0xffff } else { (f >> 15) as u16 };
                opamp[j].dvx = (df >> (15 - 11)) as i16;
                j += 1;
            }
            while j < 1 << 16 {
                opamp[j] = Opamp::default();
                j += 1;
            }
            opamp[ak as usize].dvx = opamp[ak as usize + 1].dvx;

            let solve = |n: f64, vi: i32, x: &mut i32| solve_gain_d(&opamp, n, vi, x, ak, bk, kvddt_i);
            let mut summer = vec![0u16; SUMMER[5]];
            let mut offset = 0usize;
            for k in 0..5 {
                let idiv = 2 + k;
                let size = (idiv as usize) << 16;
                let mut x = ak;
                for vi in 0..size {
                    summer[offset + vi] = solve(idiv as f64, vi as i32 / idiv, &mut x);
                }
                offset += size;
            }
            let mut mixer = vec![0u16; MIXER[8]];
            let divider = if mm == 0 { 6.0 } else { 5.0 };
            offset = 0;
            let mut size = 1usize;
            for l in 0..8usize {
                let mut idiv = l as i32;
                let n_idiv = ((idiv << 3) as f64) / divider;
                if idiv == 0 {
                    idiv = 1;
                }
                let mut x = ak;
                for vi in 0..size {
                    mixer[offset + vi] = solve(n_idiv, vi as i32 / idiv, &mut x);
                }
                offset += size;
                size = (l + 1) << 16;
            }
            let divider = if mm == 0 { 12.0 } else { 16.0 };
            let mut gain = vec![0u16; 16 << 16];
            for n8 in 0..16usize {
                let n = n8 as f64 / divider;
                let mut x = ak;
                for vi in 0..1usize << 16 {
                    gain[(n8 << 16) + vi] = solve(n, vi as i32, &mut x);
                }
            }
            let opamp_rev: Vec<u16> = opamp.iter().map(|o| o.vx).collect();
            let mut resonance = vec![0u16; 16 << 16];
            let mut f0_dac;
            let (mut vcr_kvg, mut vcr_n_ids_term) = (Vec::new(), Vec::new());
            let (mut n_snake, mut n_param) = (0, 0);
            if mm == 0 {
                for n8 in 0..16usize {
                    let n = (!n8 & 0xf) as f64 / 8.0;
                    let mut x = ak;
                    for vi in 0..1usize << 16 {
                        resonance[(n8 << 16) + vi] = solve(n, vi as i32, &mut x);
                    }
                }
                n_snake = (fi.wl_snake * tmp_n_param[0] + 0.5) as i32;
                f0_dac = build_dac_table(11, fi.dac_2r_div_r, fi.dac_term);
                for v in f0_dac.iter_mut() {
                    *v = (n16 * (fi.dac_zero + *v as f64 * fi.dac_scale / (1 << 11) as f64 - vmin) + 0.5) as u16;
                }
                let k = fi.k;
                let kvddt_n = n16 * (k * (fi.vdd - fi.vth));
                let vmin_n = vmin * n16;
                vcr_kvg = (0..1u32 << 16)
                    .map(|i| {
                        let vg = kvddt_n - ((i as f64) * (1 << 16) as f64).sqrt();
                        (k * vg - vmin_n + 0.5) as u16
                    })
                    .collect();
                let kvt = fi.k * fi.vth;
                let ut = fi.ut;
                let is = ((2.0 * fi.ucox * ut * ut) / fi.k) * fi.wl_vcr;
                let n15 = n16 / 2.0;
                let n_is = n15 * 1.0e-6 / fi.c * is;
                vcr_n_ids_term = (0..1i32 << 16)
                    .map(|i| {
                        let kvg_vx = i - (1 << 15);
                        let log_term = ((kvg_vx as f64 / n16 - kvt) / (2.0 * ut)).exp().ln_1p();
                        (n_is * log_term * log_term) as u16
                    })
                    .collect();
            } else {
                for n8 in 0..16usize {
                    let mut x = ak;
                    for vi in 0..1usize << 16 {
                        resonance[(n8 << 16) + vi] = solve(res_gain(n8), vi as i32, &mut x);
                    }
                }
                n_param = (tmp_n_param[1] * 32.0 + 0.5) as i32;
                let dac_wl: u32 = 806;
                f0_dac = vec![0u16; 1 << 11];
                f0_dac[0] = (dac_wl >> 8) as u16;
                for (n, v) in f0_dac.iter_mut().enumerate().skip(1) {
                    let mut wl = 0u32;
                    for i in 0..11 {
                        let bitmask = 1u32 << i;
                        if n as u32 & bitmask != 0 {
                            wl += dac_wl * (bitmask << 1);
                        }
                    }
                    *v = (wl >> 8) as u16;
                }
            }
            let _ = n30; // vc_min/vc_max: only in a check reSID has commented out
            let (wave_dac, env_dac, wave_zero) = if mm == 0 {
                (build_dac_table(12, 2.20, false), build_dac_table(8, 2.20, false), 0x380)
            } else {
                (build_dac_table(12, 2.00, true), build_dac_table(8, 2.00, true), 0x9e0)
            };
            t = Some(Tables {
                kvddt: kvddt_i,
                voice_scale_s14,
                voice_dc,
                filter_gain,
                vo_n16: n16,
                opamp_rev,
                summer,
                gain,
                resonance,
                mixer,
                f0_dac,
                vcr_kvg,
                vcr_n_ids_term,
                n_snake,
                n_param,
                wave_dac,
                env_dac,
                wave_zero,
            });
        }
        t.unwrap()
    }

    /// The tables for a chip, built at the first call.
    pub fn get(model: Model) -> &'static Tables {
        static T: [OnceLock<Tables>; 2] = [OnceLock::new(), OnceLock::new()];
        let m = (model == Model::Mos8580) as usize;
        T[m].get_or_init(|| Tables::build(m))
    }
}

// ---------------------------------------------------------------------------
// The filter (filter8580new.h)

/// reSID's filter noise: 1024 values of the C library's `rand() % 2^19`, taken in turn,
/// one per voice and cycle. VICE's are macOS's `rand()` (Park-Miller, seed 1) from the
/// `skip`-th call on.
pub fn noise_table(skip: u64) -> Vec<i32> {
    noise_table_seeded(1, skip)
}

/// `noise_table` after `srand(seed)`, as VICE's `-seed N` calls it: macOS's `rand()`
/// (Schrage's Park-Miller, the seed taken as an `unsigned int`, 0 as 123459876).
pub fn noise_table_seeded(seed: u64, skip: u64) -> Vec<i32> {
    let mut x = seed as u32 as i64;
    let mut next = || {
        if x == 0 {
            x = 123_459_876;
        }
        let (hi, lo) = (x / 127_773, x % 127_773);
        x = 16_807 * lo - 2_836 * hi;
        if x < 0 {
            x += 0x7fff_ffff;
        }
        x as i32
    };
    for _ in 0..skip {
        next();
    }
    (0..1024).map(|_| next() % (1 << 19)).collect()
}

/// The filter and mixer. Register writes go through `write`.
#[derive(Clone)]
pub struct Filter {
    t: &'static Tables,
    model: Model,
    fc: u32,
    res: usize,
    filt: u8,
    mode: u8,
    vol: usize,
    /// `Some(v)`: the sound uses this volume (its low nibble) whatever $D418 says (`--mute
    /// d`); `set_fixed_volume` applies it at once, a change here at the next $D418 write.
    pub fixed_volume: Option<u8>,
    /// $D418's volume as last written.
    vol_reg: u8,
    voice_mask: u8,
    sum: u8,
    mix: u8,
    vhp: i32,
    vbp: i32,
    vbp_x: i32,
    vbp_vc: i32,
    vlp: i32,
    vlp_x: i32,
    vlp_vc: i32,
    ve: i32,
    v1: i32,
    v2: i32,
    v3: i32,
    vddt_vw_2: i32,
    vw_bias: i32,
    n_dac: i32,
    n_vgt: i32,
    noise: Vec<i32>,
    noise_index: usize,
}

crate::state::walk_fields!(Filter {
    fc, res, filt, mode, vol, fixed_volume, vol_reg, voice_mask, sum, mix, vhp, vbp, vbp_x, vbp_vc,
    vlp, vlp_x, vlp_vc, ve, v1, v2, v3, vddt_vw_2, vw_bias, n_dac, n_vgt, noise, noise_index,
} skip {
    t, model, // `Audio` makes the filter with them
});

impl Filter {
    pub(crate) fn model(&self) -> Model {
        self.model
    }

    /// As VICE sets it up: the chip, voices 1-3 connected (EXT IN not), no input, the
    /// filter on, its bias (6581 500 mV, 8580 0 mV, VICE's defaults).
    ///
    /// # Panics
    /// Unless `noise` has 1024 values (`noise_table`).
    pub fn new(model: Model, noise: Vec<i32>) -> Filter {
        assert_eq!(noise.len(), 1024, "the filter noise is 1024 values");
        let t = Tables::get(model);
        let mut f = Filter {
            t,
            model,
            fc: 0,
            res: 0,
            filt: 0,
            mode: 0,
            vol: 0,
            fixed_volume: None,
            vol_reg: 0,
            voice_mask: 0xf0 | 0x07,
            sum: 0,
            mix: 0,
            vhp: 0,
            vbp: 0,
            vbp_x: 0,
            vbp_vc: 0,
            vlp: 0,
            vlp_x: 0,
            vlp_vc: 0,
            ve: 0,
            v1: 0,
            v2: 0,
            v3: 0,
            vddt_vw_2: 0,
            vw_bias: 0,
            n_dac: 0,
            n_vgt: 0,
            noise,
            noise_index: 0,
        };
        // input(0): EXT IN at the op-amp's "zero"
        f.ve = t.mixer[0] as i32; // (0 * voice_scale_s14 * 3 >> 14) + mixer[0]
        let bias = if model == Model::Mos6581 { 0.5 } else { 0.0 };
        f.adjust_filter_bias(bias);
        f.set_sum_mix();
        f
    }

    fn adjust_filter_bias(&mut self, dac_bias: f64) {
        if self.model == Model::Mos6581 {
            self.vw_bias = (dac_bias * self.t.vo_n16) as i32;
        } else {
            let fi = &INIT[1];
            let vg = VREF * (dac_bias * 6.0 / 100.0 + 1.6);
            let vgt = vg - fi.vth;
            let vmin = fi.opamp[0][0];
            self.n_vgt = (self.t.vo_n16 * (vgt - vmin) + 0.5) as i32;
        }
        self.set_w0();
    }

    fn set_w0(&mut self) {
        let t = self.t;
        if self.model == Model::Mos6581 {
            let vw = self.vw_bias + t.f0_dac[self.fc as usize] as i32;
            let d = (t.kvddt - vw) as u32;
            self.vddt_vw_2 = (d.wrapping_mul(d) >> 1) as i32;
        } else {
            self.n_dac = (t.n_param * t.f0_dac[self.fc as usize] as i32) >> 11;
        }
    }

    /// Keep the volume at `v` (low nibble) whatever $D418 says, from now on (None: $D418's
    /// again); the filter mode and routing stay as they are.
    pub fn set_fixed_volume(&mut self, v: Option<u8>) {
        self.fixed_volume = v.map(|v| v & 0x0f);
        self.vol = self.fixed_volume.unwrap_or(self.vol_reg) as usize;
    }

    /// Which voices reach the filter and mixer (bits 0-2 = voices 1-3, bit 3 = EXT IN):
    /// reSID's `set_voice_mask`, how VICE mutes a voice.
    pub fn set_voice_mask(&mut self, mask: u8) {
        self.voice_mask = 0xf0 | (mask & 0x0f);
        self.set_sum_mix();
    }

    fn set_sum_mix(&mut self) {
        self.sum = self.filt & self.voice_mask;
        self.mix = ((self.mode & 0x70) | (!(self.filt | (self.mode & 0x80) >> 5) & 0x0f)) & self.voice_mask;
    }

    /// A write to $D415-$D418.
    pub fn write(&mut self, reg: u8, v: u8) {
        match reg {
            0x15 => {
                self.fc = (self.fc & 0x7f8) | (v as u32 & 7);
                self.set_w0();
            }
            0x16 => {
                self.fc = ((v as u32) << 3 & 0x7f8) | (self.fc & 7);
                self.set_w0();
            }
            0x17 => {
                self.res = (v >> 4) as usize & 0x0f;
                self.filt = v & 0x0f;
                self.set_sum_mix();
            }
            0x18 => {
                self.mode = v & 0xf0;
                self.set_sum_mix();
                self.vol_reg = v & 0x0f;
                self.vol = (self.fixed_volume.unwrap_or(v) & 0x0f) as usize;
            }
            _ => {}
        }
    }

    #[inline]
    fn noise(&mut self) -> i32 {
        self.noise_index = (self.noise_index + 1) & 0x3ff;
        self.noise[self.noise_index]
    }

    fn integrate_6581(&self, vi: i32, vx: &mut i32, vc: &mut i32) -> i32 {
        let t = self.t;
        let kvddt = t.kvddt;
        let vgst = (kvddt - *vx) as u32;
        let vgdt = (kvddt - vi) as u32;
        let vgdt_2 = vgdt.wrapping_mul(vgdt);
        let n_i_snake = t.n_snake.wrapping_mul((vgst.wrapping_mul(vgst).wrapping_sub(vgdt_2) as i32) >> 15);
        let kvg = t.vcr_kvg[((self.vddt_vw_2 as u32).wrapping_add(vgdt_2 >> 1) >> 16) as usize] as i32;
        let vgs = kvg - *vx + (1 << 15);
        let vgd = kvg - vi + (1 << 15);
        let n_i_vcr =
            (((t.vcr_n_ids_term[vgs as usize] as i32 - t.vcr_n_ids_term[vgd as usize] as i32) as u32) << 15) as i32;
        *vc = vc.wrapping_sub(n_i_snake.wrapping_add(n_i_vcr));
        let idx = (*vc >> 15) + (1 << 15);
        *vx = t.opamp_rev[idx as usize] as i32;
        *vx + (*vc >> 14)
    }

    fn integrate_8580(&self, vi: i32, vx: &mut i32, vc: &mut i32) -> i32 {
        let t = self.t;
        let vgst = (self.n_vgt - *vx) as u32;
        let vgdt = if vi < self.n_vgt { (self.n_vgt - vi) as u32 } else { 0 };
        let n_i_rfc =
            self.n_dac.wrapping_mul((vgst.wrapping_mul(vgst).wrapping_sub(vgdt.wrapping_mul(vgdt)) as i32) >> 15) >> 4;
        *vc = vc.wrapping_sub(n_i_rfc);
        let idx = (*vc >> 15) + (1 << 15);
        *vx = t.opamp_rev[idx as usize] as i32;
        *vx + (*vc >> 14)
    }

    /// One cycle with the three voices' outputs (`Voice::output`).
    pub fn clock(&mut self, voice1: i32, voice2: i32, voice3: i32) {
        let t = self.t;
        let n1 = self.noise();
        self.v1 = (voice1.wrapping_mul(t.voice_scale_s14).wrapping_add(n1) >> 18) + t.voice_dc;
        let n2 = self.noise();
        self.v2 = (voice2.wrapping_mul(t.voice_scale_s14).wrapping_add(n2) >> 18) + t.voice_dc;
        let n3 = self.noise();
        self.v3 = (voice3.wrapping_mul(t.voice_scale_s14).wrapping_add(n3) >> 18) + t.voice_dc;
        let s = self.sum & 0xf;
        let ins = [self.v1, self.v2, self.v3, self.ve];
        let mut vi = 0;
        for (b, v) in ins.iter().enumerate() {
            if s & (1 << b) != 0 {
                vi += v;
            }
        }
        let offset = SUMMER[s.count_ones() as usize];
        let (mut vlp_x, mut vlp_vc, mut vbp_x, mut vbp_vc) = (self.vlp_x, self.vlp_vc, self.vbp_x, self.vbp_vc);
        if self.model == Model::Mos6581 {
            self.vlp = self.integrate_6581(self.vbp, &mut vlp_x, &mut vlp_vc);
            self.vbp = self.integrate_6581(self.vhp, &mut vbp_x, &mut vbp_vc);
        } else {
            self.vlp = self.integrate_8580(self.vbp, &mut vlp_x, &mut vlp_vc);
            self.vbp = self.integrate_8580(self.vhp, &mut vbp_x, &mut vbp_vc);
        }
        (self.vlp_x, self.vlp_vc, self.vbp_x, self.vbp_vc) = (vlp_x, vlp_vc, vbp_x, vbp_vc);
        let idx = offset as i32 + t.resonance[(self.res << 16) + self.vbp as usize] as i32 + self.vlp + vi;
        self.vhp = t.summer[idx as usize] as i32;
    }

    /// The mixer and volume: the SID's audio output (16 bits).
    pub fn output(&self) -> i16 {
        let t = self.t;
        let m = self.mix & 0x7f;
        let voices = [self.v1, self.v2, self.v3, self.ve];
        let filters = [self.vlp, self.vbp, self.vhp];
        let mut sum_voice = 0;
        for (b, v) in voices.iter().enumerate() {
            if m & (1 << b) != 0 {
                sum_voice += v;
            }
        }
        let mut sum_filt = 0;
        let mut any_filt = false;
        for (b, v) in filters.iter().enumerate() {
            if m & (0x10 << b) != 0 {
                sum_filt += v;
                any_filt = true;
            }
        }
        let vi = if any_filt {
            let dc_offset = 32767 * ((1 << 12) - t.filter_gain);
            ((sum_filt.wrapping_mul(t.filter_gain).wrapping_add(dc_offset)) >> 12) + sum_voice
        } else {
            sum_voice
        };
        let idx1 = MIXER[m.count_ones() as usize] as i32 + vi;
        let idx2 = t.mixer[idx1 as usize] as usize;
        (t.gain[(self.vol << 16) + idx2] as i32 - (1 << 15)) as i16
    }

    /// `Voice::output`: the waveform DAC (less its zero level) times the envelope DAC.
    #[inline]
    pub fn voice(&self, wave: u32, env: u8) -> i32 {
        (self.t.wave_dac[wave as usize] as i32 - self.t.wave_zero) * self.t.env_dac[env as usize] as i32
    }
}

// ---------------------------------------------------------------------------
// The C64's output stage (extfilt.{h,cc})

/// Low-pass (R = 10 kOhm, C = 1000 pF) and high-pass (1 kOhm, 10 uF) of the C64 board.
#[derive(Clone, Default)]
pub struct ExternalFilter {
    vlp: i32,
    vhp: i32,
}

crate::state::walk_fields!(ExternalFilter { vlp, vhp });

const W0LP_1_S7: i32 = 12; // int(1e-6/(1e-6+1e4*1e-9)*(1 << 7) + 0.5)
const W0HP_1_S17: i32 = 13; // int(1e-6/(1e-6+1e3*1e-5)*(1 << 17) + 0.5)

impl ExternalFilter {
    pub fn clock(&mut self, vi: i16) {
        let dvlp = W0LP_1_S7.wrapping_mul((((vi as i32 as u32) << 11).wrapping_sub(self.vlp as u32)) as i32) >> 7;
        let dvhp = W0HP_1_S17.wrapping_mul(self.vlp - self.vhp) >> 17;
        self.vlp += dvlp;
        self.vhp += dvhp;
    }
    pub fn output(&self) -> i32 {
        (self.vlp - self.vhp) >> 11
    }
}

// ---------------------------------------------------------------------------
// Resampling (sid.cc, SAMPLE_RESAMPLE)

const FIR_SHIFT: u32 = 15;
const RINGSIZE: usize = 1 << 14;
const FIXP_SHIFT: u32 = 16;

fn i0(x: f64) -> f64 {
    let i0e = 1e-6;
    let mut sum = 1.0;
    let mut u = 1.0;
    let mut n = 1.0;
    let halfx = x / 2.0;
    loop {
        let temp = halfx / n;
        n += 1.0;
        u *= temp * temp;
        sum += u;
        if u < i0e * sum {
            return sum;
        }
    }
}

fn clip(x: i32) -> i16 {
    x.clamp(-32768, 32767) as i16
}

/// reSID's FIR resampler from the chip's clock to `rate` samples per second.
#[derive(Clone)]
pub struct Resampler {
    cycles_per_sample: i32,
    sample_offset: i32,
    until_next: i32,
    ring: Vec<i16>,
    index: usize,
    fir: Vec<i16>,
    fir_n: usize,
    fir_res: usize,
    scale_factor: i32,
    pub(crate) clock_hz: u32,
}

crate::state::walk_fields!(Resampler {
    sample_offset, until_next, ring, index,
} skip {
    cycles_per_sample, fir, fir_n, fir_res, scale_factor, clock_hz, // from `with_clock`
});

impl Resampler {
    /// As VICE asks for it: `set_sampling_parameters(985248, SAMPLE_RESAMPLE, rate,
    /// rate * 90 / 200.0, 0.97)`.
    pub fn new(model: Model, rate: u32) -> Resampler {
        Resampler::with_clock(model, rate, 985_248)
    }

    /// `new` for a SID that runs at another clock (NTSC: 1,022,730 Hz).
    pub fn with_clock(model: Model, rate: u32, clock_hz: u32) -> Resampler {
        let clock_freq = clock_hz as f64;
        let sample_freq = rate as f64;
        let pass_freq = rate as f64 * 90.0 / 200.0;
        let filter_scale = 97.0 / 100.0;
        let cycles_per_sample = (clock_freq / sample_freq * (1 << FIXP_SHIFT) as f64 + 0.5) as i32;
        let pi = std::f64::consts::PI; // reSID: 3.1415926535897932385
        let a = -20.0 * (1.0 / (1 << 16) as f64).log10();
        let dw = (1.0 - 2.0 * pass_freq / sample_freq) * pi * 2.0;
        let wc = pi;
        let beta = 0.1102 * (a - 8.7);
        let i0beta = i0(beta);
        let mut n = ((a - 7.95) / (2.285 * dw) + 0.5) as i32;
        n += n & 1;
        let f_samples_per_cycle = sample_freq / clock_freq;
        let f_cycles_per_sample = clock_freq / sample_freq;
        let fir_n = ((n as f64 * f_cycles_per_sample) as i32 + 1) | 1;
        // log(2.0f) is a float in C++
        let bits = ((285.0 / f_cycles_per_sample).ln() / (2.0f32.ln() as f64)).ceil() as u32;
        let fir_res = 1usize << bits;
        let fir_n = fir_n as usize;
        let mut fir = vec![0i16; fir_n * fir_res];
        let half = (fir_n / 2) as i32;
        for i in 0..fir_res {
            let fir_offset = i * fir_n + fir_n / 2;
            let j_offset = i as f64 / fir_res as f64;
            for j in -half..=half {
                let jx = j as f64 - j_offset;
                let wt = wc * jx / f_cycles_per_sample;
                let temp = jx / half as f64;
                let kaiser = if temp.abs() <= 1.0 { i0(beta * (1.0 - temp * temp).sqrt()) / i0beta } else { 0.0 };
                let sincwt = if wt.abs() >= 1e-6 { wt.sin() / wt } else { 1.0 };
                let val = (1 << FIR_SHIFT) as f64 * filter_scale * f_samples_per_cycle * wc / pi * sincwt * kaiser;
                fir[(fir_offset as i32 + j) as usize] = val.round() as i16;
            }
        }
        Resampler {
            cycles_per_sample,
            sample_offset: 0,
            until_next: cycles_per_sample >> FIXP_SHIFT,
            ring: vec![0; RINGSIZE * 2],
            index: 0,
            fir,
            fir_n,
            fir_res,
            scale_factor: if model == Model::Mos8580 { 5 } else { 3 },
            clock_hz,
        }
    }

    /// One cycle's output; a sample when one is due.
    #[inline]
    pub fn cycle(&mut self, x: i32) -> Option<i16> {
        let s = clip(x);
        self.ring[self.index] = s;
        self.ring[self.index + RINGSIZE] = s;
        self.index = (self.index + 1) & (RINGSIZE - 1);
        self.until_next -= 1;
        if self.until_next > 0 {
            return None;
        }
        self.sample_offset = (self.sample_offset + self.cycles_per_sample) & 0xffff;
        let fir_res = self.fir_res as i32;
        let mut fir_offset = (self.sample_offset * fir_res) >> FIXP_SHIFT;
        let rmd = (self.sample_offset * fir_res) & 0xffff;
        let n = self.fir_n;
        let mut start = self.index + RINGSIZE - n - 1;
        let conv = |fo: i32, st: usize| -> i32 {
            let f = &self.fir[fo as usize * n..fo as usize * n + n];
            let r = &self.ring[st..st + n];
            f.iter().zip(r).fold(0i32, |acc, (&a, &b)| acc.wrapping_add(a as i32 * b as i32))
        };
        let v1 = conv(fir_offset, start);
        fir_offset += 1;
        if fir_offset == fir_res {
            fir_offset = 0;
            start += 1;
        }
        let v2 = conv(fir_offset, start);
        let mut v = v1.wrapping_add(((rmd as u32).wrapping_mul(v2.wrapping_sub(v1) as u32) >> FIXP_SHIFT) as i32);
        v >>= FIR_SHIFT;
        self.until_next = (self.sample_offset + self.cycles_per_sample) >> FIXP_SHIFT;
        Some(clip(self.scale_factor * v / 2))
    }
}
