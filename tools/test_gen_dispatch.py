#!/usr/bin/env python3
"""Mutation test for tools/gen_dispatch.py: every change to py65 that matters must
either stop the generator or change its output; harmless reformatting must change nothing.

    python3 -I tools/test_gen_dispatch.py        (also run by `cargo test`, tests/generated.rs)
"""
import importlib.util
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("gen_dispatch", ROOT / "tools/gen_dispatch.py")
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)

SRC = (ROOT / "reference/py65/devices/mpu6502.py").read_text()
BASE = gen.generate(SRC)


def sub(old, new, count=1):
    if SRC.count(old) < 1:
        sys.exit(f"mutation anchor not found: {old!r}")
    return SRC.replace(old, new, count)


LDA_IMM = '''    @instruction(name="LDA", mode="imm", cycles=2)
    def inst_0xa9(self):
        self.opLDA(self.ProgramCounter)
        self.pc += 1
'''

# (description, mutated source, expected: "same" | "error" | "differs")
MUTATIONS = [
    ("extra spaces and a comment in a decorator",
     sub('@instruction(name="LDA", mode="imm", cycles=2)', '@instruction(name="LDA",  mode="imm",   cycles=2)  # x'), "same"),
    ("keyword order changed in a decorator",
     sub('@instruction(name="LDA", mode="imm", cycles=2)', '@instruction(cycles=2, mode="imm", name="LDA")'), "same"),
    ("opcode removed", sub(LDA_IMM, ""), "error"),
    ("opcode defined twice", sub(LDA_IMM, LDA_IMM + "\n" + LDA_IMM), "error"),
    ("new opcode added", sub(LDA_IMM, LDA_IMM + LDA_IMM.replace("0xa9", "0xab")), "error"),
    ("JSR pushes pc instead of pc+1",
     sub("self.stPushWord((self.pc + 1) & self.addrMask)\n        self.pc = self.WordAt(self.pc)",
         "self.stPushWord(self.pc)\n        self.pc = self.WordAt(self.pc)"), "error"),
    ("NOP does an extra read",
     sub('def inst_0xea(self):\n        pass', 'def inst_0xea(self):\n        self.ByteAt(self.pc)'), "error"),
    ("undocumented opcodes skip two bytes",
     sub("def inst_not_implemented(self):\n        self.pc += 1", "def inst_not_implemented(self):\n        self.pc += 2"), "error"),
    ("opLDA called with a second argument",
     sub("self.opLDA(self.ProgramCounter)", "self.opLDA(self.ProgramCounter, self.x)"), "error"),
    ("cycle count changed", sub('@instruction(name="LDA", mode="imm", cycles=2)', '@instruction(name="LDA", mode="imm", cycles=3)'), "differs"),
    ("extracycles changed", sub('@instruction(name="LDA", mode="aby", cycles=4, extracycles=1)',
                                '@instruction(name="LDA", mode="aby", cycles=4)'), "differs"),
    ("pc step changed in a plain body", sub("self.opLDA(self.ProgramCounter)\n        self.pc += 1",
                                            "self.opLDA(self.ProgramCounter)\n        self.pc += 2"), "differs"),
    ("addressing mode swapped in a plain body", sub("self.opLDA(self.AbsoluteXAddr)", "self.opLDA(self.AbsoluteYAddr)"), "differs"),
    ("decimal ADC changed (hand-ported helper)", sub("if nibble0 > 9:", "if nibble0 > 10:"), "error"),
    ("addressing helper changed", sub("return self.byteMask & (self.x + self.ByteAt(self.pc))",
                                      "return self.byteMask & (self.y + self.ByteAt(self.pc))"), "error"),
    ("irq no longer checks the I flag", sub("if self.p & self.INTERRUPT:\n            return", "pass"), "error"),
    ("a flag constant changed", sub("BREAK = 16", "BREAK = 0x10 | 0"), "error"),
    ("a plain body turned into an unknown shape",
     sub("self.opLDA(self.ProgramCounter)\n        self.pc += 1", "self.opLDA(self.ProgramCounter)\n        self.pc += 1\n        self.x = 0"), "error"),
]


def main():
    failures = 0
    for desc, src, expected in MUTATIONS:
        try:
            out = gen.generate(src)
            got = "same" if out == BASE else "differs"
        except gen.GenError:
            got = "error"
        ok = got == expected
        failures += not ok
        print(f"{'ok  ' if ok else 'FAIL'} {desc}: expected {expected}, got {got}")
    if failures:
        sys.exit(f"{failures} mutation(s) not handled")
    print(f"all {len(MUTATIONS)} mutations handled")


main()
