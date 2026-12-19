#!/usr/bin/env python3
"""Record what py65's assembler, disassembler and address parser do, as the reference
for r65's (tests/asm.rs).

    python3 -I tools/py65_asm_oracle.py [PATH/TO/py65-checkout]     (default: reference/, the vendored py65)

Writes tests/data/py65_asm.txt, one case per line, fields separated by tabs. Strings are
percent-encoded (`%`, tab, newline, anything outside printable ASCII as %XX per UTF-8
byte), so any input survives.

P  maxwidth radix labels      the parser for the following lines; labels name=hex,...
N  input result               AddressParser.number
R  input result               AddressParser.range
D  pc b0b1b2 length text reads  Disassembler.instruction_at, the three bytes at pc, and
                              the addresses it read, in order (memory wraps at $FFFF as
                              r65's does; py65's list would raise IndexError past it)
A  pc statement result        Assembler.assemble

The first line ends with the number of cases, so a cut file fails the test.

Results: `=value` (hex; a range lo,hi; assembled bytes as hex), `K:message` (KeyError),
`O:value` (OverflowError with a value), `O` (without), `S:statement` (SyntaxError),
`E:type:message` (anything else; r65 must not produce it).
"""
import random
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "reference"))
from py65.devices.mpu6502 import MPU  # noqa: E402
from py65.assembler import Assembler  # noqa: E402
from py65.disassembler import Disassembler  # noqa: E402
from py65.utils.addressing import AddressParser  # noqa: E402

OUT = ROOT / "tests/data/py65_asm.txt"
REF = "py65 f857233"


def enc(s):
    out = []
    for ch in s:
        if " " <= ch <= "~" and ch != "%":
            out.append(ch)
        else:
            out.extend("%%%02X" % b for b in ch.encode("utf-8"))
    return "".join(out)


def outcome(f, show):
    try:
        return "=" + show(f())
    except KeyError as e:
        return "K:" + enc(str(e.args[0]))
    except OverflowError as e:
        return "O:%d" % e.args[0] if e.args else "O"
    except SyntaxError as e:
        return "S:" + enc(str(e.args[0]))
    except Exception as e:  # noqa: BLE001 - recorded, and r65 must never match it
        return "E:%s:%s" % (type(e).__name__, enc(str(e)))


LABEL_SETS = [
    {},
    {"start": 0xC000, "zp": 0x10, "end": 0xFFFF, "again": 0xC000, "x1": 5, "a": 0x20,
     "\u00fcber": 0x1234, "lo$": 0xFE, "loop": 0xC010},
]
CONFIGS = [(16, 16, 0), (16, 10, 0), (16, 2, 0), (16, 8, 0), (8, 16, 0), (24, 16, 1), (16, 16, 1),
           (16, 0, 0), (16, 1, 0), (16, 36, 0), (16, 37, 0), (64, 16, 1), (0, 16, 0)]

NUMBERS = [
    "", "0", "10", "ff", "FF", "ffff", "10000", "$", "$10", "$ff", "$FFFF", "$10000", "$-1", "$+10",
    "$0x10", "$0X1f", "$0x_1f", "$1_0", "$1__0", "$_1", "$1_", " 10", "10 ", "$ 10", "$10 ", "+",
    "+10", "+65535", "+65536", "++5", "+-5", "+0x10", "+1_000", "%", "%101", "%0b101", "%2", "%-1",
    "start", "start+1", "start-1", "start + 1", "start +$10", "start+%11", "start++5", "start+$1F",
    "start+10\n", "start+", "nope+1", "zp-11", "zp-$10", "end+1", "again", "x1", "a", "A",
    "\u00fcber", "\u00fcber+2", "lo$", "lo$+1", "0x10", "0b1", "0o17", "-1", "1-1", "start-",
    "\t10\n", "\u00a010", "\x1c10", "1\u2003", "ab", "AB", "z", "Z", "zz", "123456789012345678901234567890",
    "0x1f", "0X1F", "0o17", "0b101", "010", "00", "0_0", "0_1", "0x_1f", "1_000", "-0", "ffffffffffffffff",
    "10000000000000000", "$ffffffffffffffff", "$10000000000000000", "end+$1", "zp-%1",
    "$123456789012345678901234567890123456789", "start:end", "x",
]
RANGES = [
    "10:20", "20:10", "10,20", "10::20", "10:,:20", "10 : 20", "10: ", " :10", ":10", "10:",
    "start:end", "start,start+1", "1:2:3", "10", "$10:$fffff", "10 ,20", "10:\t20", "a:b",
]


def parser(cfg):
    width, radix, labels = cfg
    return AddressParser(maxwidth=width, radix=radix, labels=LABEL_SETS[labels])


def header(out, cfg):
    width, radix, labels = cfg
    lab = ",".join("%s=%x" % (enc(k).replace(",", "%2C").replace("=", "%3D"), v)
                   for k, v in LABEL_SETS[labels].items())
    out.append("P\t%d\t%d\t%s" % (width, radix, lab))


def fuzz_numbers(rnd, n):
    alphabet = "0123456789abcdefABCDEFxXoObB_+-$% \t:,"
    words = ["start", "zp", "end", "a", "x1", "lo$", "loop"]
    cases = []
    for _ in range(n):
        if rnd.random() < 0.3:
            s = rnd.choice(words) + rnd.choice(["", "+", "-", " + ", "+$", "-%", "+ "]) + \
                "".join(rnd.choice("0123456789af") for _ in range(rnd.randint(0, 3)))
        else:
            s = "".join(rnd.choice(alphabet) for _ in range(rnd.randint(0, 7)))
        cases.append(s)
    return cases


def numbers(out, rnd):
    for cfg in CONFIGS:
        header(out, cfg)
        p = parser(cfg)
        for s in NUMBERS + fuzz_numbers(rnd, 300):
            out.append("N\t%s\t%s" % (enc(s), outcome(lambda: p.number(s), lambda v: "%x" % v)))
        for s in RANGES + [a + rnd.choice([":", ",", " : ", "::", ",:"]) + b
                           for a, b in zip(fuzz_numbers(rnd, 120), fuzz_numbers(rnd, 120))]:
            out.append("R\t%s\t%s" % (enc(s), outcome(lambda: p.range(s), lambda v: "%x,%x" % v)))


class WrapLog(list):
    """64 KiB that wraps at $FFFF (as r65's reads do) and logs every read."""

    def __init__(self):
        super().__init__([0] * 0x10000)
        self.reads = []

    def __getitem__(self, addr):
        if isinstance(addr, slice):
            return list.__getitem__(self, addr)
        self.reads.append(addr & 0xFFFF)
        return list.__getitem__(self, addr & 0xFFFF)


def disassembly(out, rnd):
    mpu = MPU(memory=WrapLog())
    for labels in (0, 1):
        cfg = (16, 16, labels)
        header(out, cfg)
        dis = Disassembler(mpu, parser(cfg))
        pcs = [0x0000, 0x1234, 0xFFFD, 0xBFF0, 0xFFFF] if labels else [0x0000, 0x1234, 0xFF80, 0xFFFD, 0x007E, 0xFFFE]
        operands = [(0x00, 0x00), (0xFF, 0xFF), (0x7F, 0x80), (0x80, 0x7F), (0x10, 0xC0), (0x12, 0x34)]
        if labels:
            operands = [(0x10, 0x00), (0x00, 0xC0), (0x20, 0x00), (0xFE, 0x12), (0x0E, 0xC0), (0xFE, 0xFF)]
        for op in range(256):
            for pc in pcs:
                for b1, b2 in operands:
                    for i, b in enumerate((op, b1, b2)):
                        list.__setitem__(mpu.memory, (pc + i) & 0xFFFF, b)
                    mpu.memory.reads.clear()
                    length, text = dis.instruction_at(pc)
                    reads = ",".join("%x" % a for a in mpu.memory.reads)
                    out.append("D\t%04x\t%02x%02x%02x\t%d\t%s\t%s" % (pc, op, b1, b2, length, enc(text), reads))


ASM = [
    "", "???", "NOP", "nop", " nop ", "ASL", "ASL A", "asl a", "ASL  A", "ROL A ", "LDA", "LDA #",
    "LDA #$10", "lda #$10", "LDA #10", "LDA #+10", "LDA #%101", "LDA #$100", "LDA #-1", "LDA #'A'",
    "LDA #'A", "LDA #'", "LDA #\"z\"", "LDA #'\u00e9'", "LDA #'\u20ac'", "LDA #$10,X", "LDA #start",
    "LDA #zp", "LDA #x1", "LDA $10", "LDA $0010", "LDA $10,X", "LDA $10,x", "LDA $10 ,X", "LDA $10, X",
    "LDA $1000,Y", "LDX $10,Y", "LDA $10,Y", "STX $1000,Y", "LDA ($10,X)", "LDA ($10),Y",
    "lda ( $10 ) , y", "LDA ($10)", "LDA ($1000,X)", "JMP ($1234)", "JMP ($12)", "JMP $1234",
    "JMP start", "JMP start+3", "JMP nope", "JMP end+1", "JSR $FFD2", "jsr \u00fcber", "BNE $0010",
    "BNE $C000", "BEQ start", "BPL loop", "BCC $0000", "BCS $FFFF", "BVC +10", "LDA a", "LDA A",
    "LDA (a),Y", "LDA lo$", "INC $10,X", "STA $FFFF,X", "LDA0 $10", "LDA7 $10", "LDA8 $10",
    "[[[ $10", "`_^ $10", "ABC $10", "LDA $10 $20", "LDA $10,X,Y", "LDA ($10,X),Y", "LDA $10)",
    "LDA (($10))", "LDA $10XX", "LDA $10)X", "LDAX $10", "LDA\t$10", "LDA\u00a0$10", "LDA\x1c$10",
    "stra\u00dfe $10", "LDA $", "LDA %", "LDA +", "LDA $-1", "LDA $10000", "LDA 1_0", "LDA $0x10",
    "LDA ,X", "LDA (,X)", "LDA #$10)", "BRK", "RTS", "rti",
    "LDA #$00", "LDA #$FF", "LDA #0", "LDA #ff", "LDA #+255", "LDA #+256", "LDA #%11111111",
    "LdA #$10", "lDa $10,x", "Jmp ($1234)", "bNe $0010", "LDA 10", "LDA 0x10", "LDA 010", "LDA #10",
]
# branch distances at both ends of the reach and one past, from $1000
BRANCHES = ["BNE $1081", "BNE $0f82", "BNE $1082", "BNE $0f81", "BNE $1002", "BEQ $1001", "BMI $1000"]


def assembly(out, rnd):
    mpu = MPU()
    for labels in (0, 1):
        cfg = (16, 16, labels)
        header(out, cfg)
        asm = Assembler(mpu, parser(cfg))
        dis = Disassembler(mpu, parser(cfg))
        cases = []
        for s in ASM:
            for pc in (0x0000, 0xC000, 0xFFFE, 0xFFFF, 0x10000):
                cases.append((pc, s))
        cases += [(0x1000, s) for s in BRANCHES]
        # every instruction as the disassembler writes it, and spelled other ways
        for op in range(256):
            pc = rnd.choice([0x0000, 0x0800, 0xC000, 0xFFFD])
            b1, b2 = rnd.randrange(256), rnd.randrange(256)
            mpu.memory[pc:pc + 3] = [op, b1, b2]
            text = dis.instruction_at(pc)[1]
            cases.append((pc, text))
            cases.append((pc, text.lower()))
            cases.append((rnd.randrange(0x10000), text.replace(" ", "  ").replace(",", " , ")))
        # random statements
        mnemonics = sorted({m for m, _ in mpu.disassemble})
        pieces = ["(", ")", "$", "#", ",", "X", "x", "Y", "y", " ", "A", "a", "+", "%", "'",
                  "0", "1", "10", "ff", "FF", "c000", "$10", "$1000", "start", "zp", "end", "-"]
        for _ in range(2500):
            m = rnd.choice(mnemonics) if rnd.random() < 0.85 else \
                "".join(rnd.choice("ABCDLNOPSTXYZaz[_`0123456789") for _ in range(rnd.randint(2, 5)))
            if rnd.random() < 0.5:
                m = m.lower()
            s = m + rnd.choice(["", " ", " ", "  "]) + \
                "".join(rnd.choice(pieces) for _ in range(rnd.randint(0, 6)))
            cases.append((rnd.choice([0, 0x1000, 0xC000, rnd.randrange(0x10000), 0xFFFF]), s))
        for pc, s in cases:
            out.append("A\t%x\t%s\t%s" % (pc, enc(s), outcome(lambda: asm.assemble(s, pc),
                                                               lambda b: "".join("%02x" % x for x in b))))
    # numbers without a prefix in other radixes, assembled
    for cfg in ((16, 10, 0), (16, 2, 0), (16, 0, 0)):
        header(out, cfg)
        asm = Assembler(mpu, parser(cfg))
        for s in ASM:
            out.append("A\t%x\t%s\t%s" % (0xC000, enc(s), outcome(lambda: asm.assemble(s, 0xC000),
                                                                   lambda b: "".join("%02x" % x for x in b))))


def main():
    rnd = random.Random(6502)
    out = []
    numbers(out, rnd)
    disassembly(out, rnd)
    assembly(out, rnd)
    cases = sum(1 for line in out if not line.startswith("P"))
    out.insert(0, "# r65 oracle fixture: assembler, disassembler, address parser, %s, cases %d" % (REF, cases))
    OUT.write_text("\n".join(out) + "\n", encoding="ascii")
    print("%s: %d lines" % (OUT.relative_to(ROOT), len(out)))


if __name__ == "__main__":
    main()
