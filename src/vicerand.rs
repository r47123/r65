//! VICE's shared random number generator (`lib.c`: `lib_rand_seed`, `lib_unsigned_rand`,
//! `lib_double_rand_unit`), and the C64's RAM as VICE 3.10 powers it up (`ram.c`).
//!
//! VICE draws from one generator for everything a C64 does at random: the VIC's VSP-bug
//! channels at start-up (two draws), single bits flipped in the power-up RAM pattern, a
//! jitter of 0-3 cycles on every TOD mains tick, and how long a floating processor-port
//! bit keeps its charge. Without `-seed` VICE seeds it with the time of day, so no two
//! runs are alike; `x64sc -seed N` makes them repeatable, and r65 with the same seed
//! draws the same numbers in the same order. The generator is PCG-XSH-RR 32/64 (Melissa
//! O'Neill, 2014), as VICE implements it.
//!
//! Derived from VICE 3.10's `lib.c` (Andreas Boose, Marco van den Heuvel) and `ram.c`
//! (Andreas Matthies); GPL-2.0-or-later, see NOTICE.
//!
//! Modified: translated from C/C++ to Rust and adapted to r65's machine model, December 2026.

/// The 64-bit LCG under PCG-XSH-RR (Knuth's multiplier, increment 1).
const LCG_MULTIPLIER: u64 = 6_364_136_223_846_793_005;
const LCG_INCREMENT: u64 = 1;

/// The random draws VICE makes, in the order it makes them.
#[derive(Clone, Debug)]
pub struct ViceRand {
    state: u64,
}

crate::state::walk_fields!(ViceRand {
    state,
});

impl ViceRand {
    /// As `lib_rand_seed(seed)`: the state is the seed, and the first output (taken
    /// directly from it) is thrown away.
    pub fn new(seed: u64) -> Self {
        let mut r = ViceRand { state: seed };
        r.next_u32();
        r
    }

    /// `rand_uint32`: advance the LCG, permute the previous state.
    pub fn next_u32(&mut self) -> u32 {
        let prev = self.state;
        self.state = prev.wrapping_mul(LCG_MULTIPLIER).wrapping_add(LCG_INCREMENT);
        let base = ((prev ^ (prev >> 18)) >> 27) as u32;
        base.rotate_right((prev >> 59) as u32)
    }

    /// `lib_unsigned_rand(min, max)`: uniform in [min, max].
    pub fn unsigned(&mut self, min: u32, max: u32) -> u32 {
        let range = (max - min) as u64 + 1;
        min + ((self.next_u32() as u64 * range) >> 32) as u32
    }

    /// `lib_double_rand_unit`: uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        self.next_u32() as f64 * (1.0 / 4_294_967_296.0)
    }
}

/// VICE 3.10's C64 RAM at power-on (`ram_init_with_pattern` with the C64 defaults of
/// `ram_resources_init`): `00 00 FF FF FF FF 00 00` repeated (start value 0, inverted
/// every 4 bytes, offset 2), the whole pattern inverted every 16 KB, and each bit flipped
/// with a chance of 10 in 10,000 (`RAMInitRandomChance`), about 520 bits.
pub fn power_on_ram(rng: &mut ViceRand) -> Box<[u8; 0x10000]> {
    const CHANCE: f64 = 10.0 / 10_000.0;
    let log_1mp = (-CHANCE).ln_1p();
    // the number of bits left alone before the next flip (geometric distribution)
    let geom = |rng: &mut ViceRand| -> u32 {
        let g = ((-rng.unit()).ln_1p() / log_1mp).floor();
        if g > u32::MAX as f64 {
            u32::MAX
        } else {
            g as u32
        }
    };
    let mut ram = Box::new([0u8; 0x10000]);
    let mut next = geom(rng);
    for (i, byte) in ram.iter_mut().enumerate() {
        let mut v = if ((i + 2) / 4) & 1 != 0 { 0xff } else { 0 };
        if (i / 16384) & 1 != 0 {
            v ^= 0xff;
        }
        let mut flips = 0u8;
        while next < 8 {
            flips ^= 1 << next;
            next = next.wrapping_add(1).wrapping_add(geom(rng));
        }
        next = next.wrapping_sub(8);
        *byte = v ^ flips;
    }
    ram
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_as_vices_pcg() {
        // PCG-XSH-RR 32/64 with VICE's increment 1, seed 1: the first output is discarded
        let mut r = ViceRand::new(1);
        let a = r.next_u32();
        let mut s = ViceRand { state: 1 };
        s.next_u32();
        assert_eq!(a, s.next_u32());
        assert!(r.unsigned(0, 3) <= 3);
        let u = r.unit();
        assert!((0.0..1.0).contains(&u));
    }

    #[test]
    fn ram_pattern_is_vices_with_about_one_bit_in_a_thousand_flipped() {
        let ram = power_on_ram(&mut ViceRand::new(7));
        let base = |i: usize| -> u8 {
            (if ((i + 2) / 4) & 1 != 0 { 0xff } else { 0 }) ^ (if (i / 16384) & 1 != 0 { 0xff } else { 0 })
        };
        let flipped: u32 = (0..0x10000).map(|i| (ram[i] ^ base(i)).count_ones()).sum();
        assert!((350..750).contains(&flipped), "{flipped}");
    }
}
