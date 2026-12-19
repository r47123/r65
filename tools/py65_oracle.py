#!/usr/bin/env python3
"""Record what real py65 does, as the reference for r65's tests (tests/oracle.rs).

    python3 -I tools/py65_oracle.py [PATH/TO/py65-checkout]     (default: reference/, the vendored py65)

Writes three fixtures into tests/data/:

py65_steps.txt      single steps. Part "random": 64 cases per opcode, random A/X/Y/SP/P/PC,
                    every 4th round with the effective zero-page pointer forced to $FF.
                    Part "boundary": every opcode at PC $FFFD/$FFFE/$FFFF/$01FD/$0100/$00FE
                    with SP $00/$01/$FE/$FF and operands that hit page and pointer wraps.
py65_adcsbc.bin     ADC #imm and SBC #imm for every A, operand, carry, binary and decimal:
                    2 bytes (A, P) per case, loop order op(69,E9), D, C, A, operand.
                    P before = $30 | D | C | (A^operand)&1 ? $C2 : 0 (so N/V/Z must be cleared).
py65_sequences.txt  event sequences (construct, step, irq, nmi, reset, set registers), full state after each.

Memory bytes are a fixed hash of (seed, address); tests/oracle.rs computes the same hash.
py65 raises IndexError on an access past $FFFF; r65 wraps instead (its one intended
difference). The memory here wraps the address the same way, so these fixtures describe
exactly the intended behaviour: identical to py65 wherever py65 does not raise.

Step line:     seed a x y sp p pc preset | STATE | accesses
Sequence line: event | STATE | accesses          (a sequence starts with "S seed start|-")
STATE:         a x y sp p pc cycles excycles addcycles      (hex except the three counts)
accesses:      r:addr=val / w:addr=val in order
"""
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "reference"))
from py65.devices.mpu6502 import MPU  # noqa: E402

M32 = 0xFFFFFFFF
DATA = ROOT / "tests/data"
REF = "py65 f857233"


def h32(seed, addr):
    h = ((addr * 0x9E3779B1) ^ (seed * 0x85EBCA77)) & M32
    h ^= h >> 15
    h = (h * 0x2C1B3C6D) & M32
    h ^= h >> 12
    return h


class Mem:
    def __init__(self, seed):
        self.seed, self.over, self.log = seed, {}, []

    def peek(self, addr):
        v = self.over.get(addr)
        return (h32(self.seed, addr) & 0xFF) if v is None else v

    def __getitem__(self, addr):
        if not isinstance(addr, int):
            raise TypeError(addr)
        addr &= 0xFFFF
        v = self.peek(addr)
        self.log.append(f"r:{addr:04x}={v:02x}")
        return v

    def __setitem__(self, addr, v):
        addr &= 0xFFFF
        if not 0 <= v <= 0xFF:
            raise ValueError(v)
        self.over[addr] = v
        self.log.append(f"w:{addr:04x}={v:02x}")


def state(m):
    return (f"{m.a:02x} {m.x:02x} {m.y:02x} {m.sp:02x} {m.p:02x} {m.pc:04x} "
            f"{m.processorCycles} {m.excycles} {int(m.addcycles)}")


def one_step(seed, op, a, x, y, sp, p, pc, presets):
    mem = Mem(seed)
    for addr, val in presets.items():
        mem.over[addr & 0xFFFF] = val
    mem.over[pc] = op  # the opcode wins over a preset at the same place
    mpu = MPU(memory=mem, pc=pc)
    mpu.a, mpu.x, mpu.y, mpu.sp, mpu.p = a, x, y, sp, p
    mpu.processorCycles = 0
    over = ",".join(f"{k:04x}={v:02x}" for k, v in sorted(mem.over.items()))
    before = f"{seed:08x} {a:02x} {x:02x} {y:02x} {sp:02x} {p:02x} {pc:04x} {over}"
    mem.log = []
    mpu.step()
    return f"{before} | {state(mpu)} | {' '.join(mem.log)}"


def regs(seed):
    r = h32(seed ^ 0xA5A5A5A5, 7)
    r2 = h32(seed ^ 0x5A5A5A5A, 11)
    return r & 0xFF, (r >> 8) & 0xFF, (r >> 16) & 0xFF, (r >> 24) & 0xFF, r2 & 0xFF, r2 >> 8


def pointer_operand(op, x):
    """Operand byte that makes the effective zero-page pointer $FF."""
    return (0xFF - x) & 0xFF if MPU.disassemble[op][1] == "inx" else 0xFF


def steps():
    lines = []
    n_random = 64
    for i in range(256 * n_random):
        op = i % 256
        seed = (i * 2654435761 + 12345) & M32
        a, x, y, sp, p, r2 = regs(seed)
        pc = 0x0200 + (r2 % 0xFD00)
        presets = {}
        if (i // 256) % 4 == 0:
            presets[pc + 1] = pointer_operand(op, x)
        lines.append(one_step(seed, op, a, x, y, sp, p, pc, presets))
    n_boundary = 0
    for op in range(256):
        for pc in (0xFFFD, 0xFFFE, 0xFFFF, 0x01FD, 0x0100, 0x00FE):
            for k, sp in enumerate((0x00, 0x01, 0xFE, 0xFF)):
                seed = ((op << 20 | pc << 2 | k) * 2246822519) & M32
                a, x, y, _, p, _ = regs(seed)
                # alternate operands: pointer at $FF, branch back over zero ($80), $00, $FF
                operand = (pointer_operand(op, x), 0x80, 0x00, 0xFF)[k]
                lines.append(one_step(seed, op, a, x, y, sp, p, pc, {pc + 1: operand}))
                n_boundary += 1
    head = f"# r65 oracle fixture: steps, {REF}, random={256 * n_random} per_opcode={n_random} boundary={n_boundary}"
    (DATA / "py65_steps.txt").write_text(head + "\n" + "\n".join(lines) + "\n")
    print(f"py65_steps.txt: {len(lines)} cases")


def adcsbc():
    mem = [0] * 0x10000
    out = bytearray()
    mpu = MPU(memory=mem, pc=0x1000)
    for op in (0x69, 0xE9):
        mem[0x1000] = op
        for d in (0, 1):
            for c in (0, 1):
                for a in range(256):
                    for data in range(256):
                        mem[0x1001] = data
                        mpu.pc = 0x1000
                        mpu.a = a
                        mpu.p = 0x30 | (d << 3) | c | (0xC2 if (a ^ data) & 1 else 0)
                        mpu.step()
                        out += struct.pack("BB", mpu.a, mpu.p)
    (DATA / "py65_adcsbc.bin").write_bytes(bytes(out))
    print(f"py65_adcsbc.bin: {len(out) // 2} cases")


def sequences():
    lines = [f"# r65 oracle fixture: sequences, {REF}"]
    n_seq, n_events = 400, 24
    for s in range(n_seq):
        seed = (s * 2654435761 + 777) & M32
        r = h32(seed, 99)
        start = None if r & 3 == 0 else (r >> 8) & 0xFFFF
        lines.append(f"S {seed:08x} {'-' if start is None else f'{start:04x}'}")
        mem = Mem(seed)
        mpu = MPU(memory=mem, pc=start)
        lines.append(f"C | {state(mpu)} | {' '.join(mem.log)}")
        for e in range(n_events):
            mem.log = []
            pick = h32(seed, 1000 + e) % 100
            if pick < 12:
                # arbitrary registers (any P, so also states py65 never reaches by itself)
                a, x, y, sp, pp, _ = regs(seed ^ e)
                mpu.a, mpu.x, mpu.y, mpu.sp, mpu.p = a, x, y, sp, pp
                lines.append(f"regs {a:02x} {x:02x} {y:02x} {sp:02x} {pp:02x} | {state(mpu)} | ")
                continue
            if pick < 70:
                name = "step"
                mpu.step()
            elif pick < 82:
                name = "irq"
                mpu.irq()
            elif pick < 92:
                name = "nmi"
                mpu.nmi()
            else:
                name = "reset"
                mpu.reset()
            lines.append(f"{name} | {state(mpu)} | {' '.join(mem.log)}")
    (DATA / "py65_sequences.txt").write_text("\n".join(lines) + "\n")
    print(f"py65_sequences.txt: {n_seq} sequences of {n_events} events")


DATA.mkdir(parents=True, exist_ok=True)
steps()
adcsbc()
sequences()
