#!/usr/bin/env python3
"""Run Klaus Dormann's functional test on real py65 and time it.

    python3 -I tools/py65_klaus.py PATH/TO/py65-checkout testdata/6502_functional_test.bin

Prints where it trapped, instructions, cycles and seconds, to compare with
`cargo run --release --example klaus_bench`.
"""
import sys
import time

sys.path.insert(0, sys.argv[1])
from py65.devices.mpu6502 import MPU  # noqa: E402

mem = list(open(sys.argv[2], "rb").read())
mpu = MPU(memory=mem, pc=0x0400)
steps = 0
t0 = time.perf_counter()
while True:
    pc = mpu.pc
    mpu.step()
    steps += 1
    if mpu.pc == pc:
        break
dt = time.perf_counter() - t0
print(f"py65: trapped at ${mpu.pc:04x}, {steps} instructions, {mpu.processorCycles} cycles, "
      f"{dt:.1f} s, {steps / dt / 1e6:.2f} M instructions/s")
