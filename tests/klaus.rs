//! Klaus Dormann's 6502 functional test (incl. decimal mode with valid BCD).
//! Needs testdata/6502_functional_test.bin: run tools/fetch-testdata.sh once.
//! Without it the test says so and passes (so `cargo test` works offline), unless
//! R65_REQUIRE_KLAUS=1. Any other read error fails.

mod common;

use r65::Mpu;

pub const SUCCESS: u16 = 0x3469;

#[test]
fn klaus_functional_test_passes() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/testdata/6502_functional_test.bin");
    let image = match std::fs::read(path) {
        Ok(image) => image,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && std::env::var("R65_REQUIRE_KLAUS").is_err() => {
            common::skipped(&format!("{path} missing, run tools/fetch-testdata.sh (R65_REQUIRE_KLAUS=1 makes this fail)"));
            return;
        }
        Err(e) => panic!("{path}: {e}"),
    };
    assert_eq!(image.len(), 0x10000, "unexpected image size");
    let mut mem = Box::new([0u8; 0x10000]);
    mem.copy_from_slice(&image);
    let mut mpu = Mpu::with_start_pc(&mut *mem, Some(0x0400));
    let mut steps: u64 = 0;
    loop {
        let pc = mpu.pc;
        mpu.step(&mut *mem);
        steps += 1;
        if mpu.pc == pc {
            break; // a trap: jmp * or a branch to itself
        }
        assert!(steps < 200_000_000, "runaway at {:04x}", mpu.pc);
    }
    assert_eq!(
        mpu.pc, SUCCESS,
        "trapped at ${:04x} (look it up in 6502_functional_test.lst); test number in $0200 = {:02x}",
        mpu.pc, mem[0x200]
    );
    // Pinned image (tools/fetch-testdata.sh): the same counts as real py65 (tools/py65_klaus.py).
    assert_eq!((steps, mpu.processor_cycles), (30_646_177, 96_240_569), "instruction/cycle count changed");
}
