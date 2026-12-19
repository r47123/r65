//! Time r65 on Klaus Dormann's functional test (run tools/fetch-testdata.sh first).
//!     cargo run --release --example klaus_bench
use std::time::Instant;

use r65::Mpu;

fn main() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/6502_functional_test.bin");
    let image = std::fs::read(path).expect("run tools/fetch-testdata.sh first");
    let mut best = f64::MAX;
    let (mut steps, mut cycles, mut end) = (0u64, 0u64, 0u16);
    for _ in 0..5 {
        let mut mem = Box::new([0u8; 0x10000]);
        mem.copy_from_slice(&image);
        let mut mpu = Mpu::with_start_pc(&mut *mem, Some(0x0400));
        steps = 0;
        let t0 = Instant::now();
        loop {
            let pc = mpu.pc;
            mpu.step(&mut *mem);
            steps += 1;
            if mpu.pc == pc {
                break;
            }
        }
        best = best.min(t0.elapsed().as_secs_f64());
        cycles = mpu.processor_cycles;
        end = mpu.pc;
    }
    println!(
        "r65:  trapped at ${end:04x}, {steps} instructions, {cycles} cycles, {best:.3} s (best of 5), {:.0} M instructions/s",
        steps as f64 / best / 1e6
    );
}
