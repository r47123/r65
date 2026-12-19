#!/usr/bin/env python3
"""r65py against py65 (the vendored copy in r65/reference), step for step.

Random memory, random registers, a mix of step/irq/nmi/reset; after every event the
registers, cycle counters and the ordered list of memory accesses must be identical.
Then the same with a plain bytearray (r65py's direct path), and exceptions raised by
the memory object. Run: python/build.sh, then python3 -I python/test_vs_py65.py
"""
import os
import random
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "target", "py"))
sys.path.insert(0, os.path.join(HERE, "..", "reference"))

from py65.devices.mpu6502 import MPU as Py65  # noqa: E402
from r65py import MPU as R65  # noqa: E402


class LogMem:
    """Memory that logs every access in order, like the C64 scripts' I/O classes."""

    def __init__(self, data):
        self.ram = bytearray(data)
        self.log = []

    def __getitem__(self, addr):
        self.log.append(("r", addr))
        return self.ram[addr]

    def __setitem__(self, addr, value):
        self.log.append(("w", addr, value))
        self.ram[addr] = value & 0xFF


def state(m):
    return (m.a, m.x, m.y, m.sp, m.p, m.pc, m.processorCycles, m.excycles, int(m.addcycles))


def sequences(runs, events, seed):
    rng = random.Random(seed)
    checked = 0
    for run in range(runs):
        data = bytes(rng.randrange(256) for _ in range(0x10000))
        start = rng.choice([None, rng.randrange(0x10000)])
        a, b = LogMem(data), LogMem(data)
        pm, rm = Py65(memory=a, pc=start), R65(memory=b, pc=start)
        assert state(pm) == state(rm) and a.log == b.log, f"run {run}: construction"
        for ev in range(events):
            a.log.clear()
            b.log.clear()
            kind = rng.choices(["step", "irq", "nmi", "reset", "regs"], [90, 3, 2, 1, 4])[0]
            if kind == "regs":
                for r in ("a", "x", "y", "sp", "p"):
                    v = rng.randrange(256)
                    setattr(pm, r, v)
                    setattr(rm, r, v)
                v = rng.randrange(0x10000)
                pm.pc = rm.pc = v
            else:
                getattr(pm, kind)()
                getattr(rm, kind)()
            assert state(pm) == state(rm), f"run {run} event {ev} {kind}: {state(pm)} != {state(rm)}"
            assert a.log == b.log, f"run {run} event {ev} {kind}: accesses differ"
            assert a.ram == b.ram, f"run {run} event {ev} {kind}: memory differs"
            checked += 1
    return checked


def bytearray_path(steps, seed):
    rng = random.Random(seed)
    data = bytearray(rng.randrange(256) for _ in range(0x10000))
    pm, rm = Py65(memory=LogMem(data)), R65(memory=bytearray(data))
    for i in range(steps):
        pm.step()
        rm.step()
        assert state(pm) == state(rm), f"bytearray step {i}"
    assert pm.memory.ram == rm.memory, "bytearray memory"
    # run(): the same as n steps, stopping before an address in `until`
    r2 = R65(memory=bytearray(data))
    assert r2.run(steps) == steps and state(r2) == state(rm)
    r3 = R65(memory=bytearray(data))
    stop = rm.pc
    n = r3.run(steps * 2, until=[stop])
    assert r3.pc == stop and n <= steps
    return steps


class Boom(Exception):
    pass


class Faulty(LogMem):
    def __getitem__(self, addr):
        if addr == 0xD012:
            raise Boom("read $D012")
        return super().__getitem__(addr)

    def __setitem__(self, addr, value):
        if addr == 0xD012:
            raise Boom("write $D012")
        super().__setitem__(addr, value)


def exceptions():
    """A memory object that raises: the instruction stops at that access in both, with
    the same registers, cycle counters and access log up to it."""
    progs = [
        bytes([0xAD, 0x12, 0xD0]),        # LDA $D012: fails on the read of the operand's address
        bytes([0x8D, 0x12, 0xD0]),        # STA $D012: fails on the write
        bytes([0xEE, 0x12, 0xD0]),        # INC $D012: fails on the read, nothing written
        bytes([0x20, 0x12, 0xD0]),        # JSR $D012: pushes, then the opcode at $D012 next step
        bytes([0xB1, 0x10]),              # LDA ($10),Y with ($10) = $D000, Y = $12
    ]
    for prog in progs:
        states = []
        for cls in (Py65, R65):
            mem = Faulty(bytes(0x10000))
            mem.ram[0:len(prog)] = prog
            mem.ram[0x10:0x12] = bytes([0x00, 0xD0])
            m = cls(memory=mem)
            m.y = 0x12
            mem.log.clear()
            raised = False
            for _ in range(2):
                try:
                    m.step()
                except Boom:
                    raised = True
                    break
            assert raised, "%s: the memory object's exception did not come out of step()" % cls
            states.append((state(m), mem.log[:]))
        assert states[0] == states[1], "after %s: py65 %s, r65py %s" % (prog.hex(), states[0], states[1])
    # and the next step works
    mem.ram[0x40] = 0xEA
    m.pc = 0x40
    m.step()
    assert m.pc == 0x41


def speed():
    data = bytearray(0x10000)
    # a loop: INX; BNE -3; INY; JMP $0000
    data[0:7] = bytes([0xE8, 0xD0, 0xFD, 0xC8, 0x4C, 0x00, 0x00])
    n = 300_000
    out = {}
    for name, cls, mem in (("py65", Py65, list(data)), ("r65py step()", R65, bytearray(data)),
                           ("r65py run()", R65, bytearray(data))):
        m = cls(memory=mem)
        t = time.perf_counter()
        if name.endswith("run()"):
            m.run(n)
        else:
            for _ in range(n):
                m.step()
        out[name] = time.perf_counter() - t
    for k, v in out.items():
        print(f"  {k:14} {n / v / 1e6:8.2f} M instructions/s")


if __name__ == "__main__":
    print("sequences:", sequences(runs=60, events=3000, seed=65), "events identical")
    print("bytearray:", bytearray_path(100_000, seed=6502), "steps identical")
    exceptions()
    print("exceptions: ok")
    speed()
