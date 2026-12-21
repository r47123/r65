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


def interop():
    """What py65 users and its own tools lean on beyond step(): callbacks that look at the
    CPU, bytearray subclasses, py65's assembler and disassembler, subclasses, cycles
    through memory, run()'s arguments and its end at a JAM."""
    import gc
    import signal
    import weakref
    from py65.assembler import Assembler
    from py65.disassembler import Disassembler

    # a memory object reads the CPU's cycle counter (as I/O timers do), as py65 shows it
    class Peek:
        def __init__(self, data):
            self.ram = bytearray(data)
            self.seen = []
            self.cpu = None

        def __getitem__(self, addr):
            self.seen.append(self.cpu.processorCycles)
            return self.ram[addr]

        def __setitem__(self, addr, value):
            self.ram[addr] = value

    seen = []
    for cls in (Py65, R65):
        mem = Peek(bytes([0xA9, 0x2A, 0xEA]) + bytes(0x10000 - 3))
        m = cls(memory=mem)
        mem.cpu = m
        mem.seen.clear()
        m.step()
        m.step()
        seen.append((mem.seen, m.a, m.pc))
    assert seen[0] == seen[1], seen

    # nested execution and register writes from memory are refused, not a crash
    class Nested(Peek):
        def __getitem__(self, addr):
            if addr == 0 and self.cpu is not None:
                cpu, self.cpu = self.cpu, None
                try:
                    cpu.step()
                except RuntimeError:
                    pass
                else:
                    raise AssertionError("a nested step ran")
                try:
                    cpu.a = 1
                except RuntimeError:
                    pass
                else:
                    raise AssertionError("a register was set mid-instruction")
            return self.ram[addr]
    mem = Nested(bytes([0xEA, 0xEA]) + bytes(0x10000 - 2))
    m = R65(memory=mem)
    mem.cpu = m
    m.step()
    assert m.pc == 1

    # a bytearray subclass is a memory object: its methods are called
    class Mapped(bytearray):
        def __getitem__(self, addr):
            return 99 if addr == 1 else bytearray.__getitem__(self, addr)
    for cls in (Py65, R65):
        mem = Mapped(bytes([0xA9, 42, 0x85, 0x10]) + bytes(0x10000 - 4))
        m = cls(memory=mem)
        m.step()
        m.step()
        assert (m.a, mem[0x10]) == (99, 99), (cls, m.a, mem[0x10])

    # py65's own assembler and disassembler
    for cls in (Py65, R65):
        assert Assembler(cls()).assemble("LDA #$10") == [0xA9, 0x10]
        assert Disassembler(cls()).instruction_at(0) == (1, "BRK")
    assert R65.disassemble == Py65().disassemble
    assert R65.cycletime == Py65().cycletime and R65.extracycles == Py65().extracycles

    # a subclass initialises through super().__init__, its own arguments pass
    for base in (Py65, R65):
        class Child(base):
            def __init__(self, entry):
                super().__init__(memory=bytearray([0xEA] * 0x10000), pc=entry)
        c = Child(entry=0x1000)
        c.step()
        assert (c.pc, c.ByteAt(0x1000)) == (0x1001, 0xEA), base

    # memory that refers back to its MPU is collected
    class Back(bytearray):
        pass
    mem = Back(0x10000)
    cpu = R65(memory=mem)
    mem.cpu = cpu
    ref = weakref.ref(mem)
    del mem, cpu
    gc.collect()
    assert ref() is None, "the cycle was not collected"

    # ByteAt / WordAt in Python's arithmetic, out-of-range bytes refused
    class Wide:
        def __getitem__(self, addr):
            return addr & 0x1FF
    for cls in (Py65, R65):
        m = cls(memory=Wide(), pc=0)
        assert m.WordAt(2 ** 63 - 1) == 0x1FF + (0 << 8), cls
    try:
        R65(memory=[0x1EA] + [0] * 0xFFFF).step()
    except ValueError:
        pass
    else:
        raise AssertionError("a memory value of 0x1EA was taken")

    # run(): any iterable, a huge length, the end at a JAM
    m = R65(memory=bytearray([0xEA] * 0x10000))
    assert m.run(10, until={5}) == 5
    assert m.run(10, until=(a for a in [7])) == 2

    class Huge:
        def __len__(self):
            return sys.maxsize

        def __iter__(self):
            return iter(())
    assert m.run(3, until=Huge()) == 3
    j = R65(memory=bytearray([0x02] + [0xEA] * 0xFFFF))
    j.real_chip = True
    assert j.run(5) == 1 and j.jammed
    try:
        j.real_chip = False
    except ValueError:
        pass
    else:
        raise AssertionError("left real-chip mode while jammed")
    j.reset()
    assert not j.jammed

    # a signal stops a long run() between batches
    m = R65(memory=bytearray([0x4C, 0, 0] + [0] * 0xFFFD))  # JMP $0000
    signal.setitimer(signal.ITIMER_REAL, 0.05)
    old = signal.signal(signal.SIGALRM, lambda *_: (_ for _ in ()).throw(KeyboardInterrupt))
    try:
        m.run(10 ** 12)
    except KeyboardInterrupt:
        pass
    else:
        raise AssertionError("the run did not stop")
    finally:
        signal.signal(signal.SIGALRM, old)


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
    interop()
    print("interop: ok")
    speed()
