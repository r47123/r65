#!/usr/bin/env python3
"""Generate src/dispatch.rs and src/tables.rs from py65's mpu6502.py.

    python3 -I tools/gen_dispatch.py [--check | --fingerprints] [PATH/TO/mpu6502.py]

Default path: reference/py65/devices/mpu6502.py (the vendored py65).
--check         generate in memory and compare with the files on disk (exit 1 if they differ)
--fingerprints  print the fingerprints of the current source (after re-porting by hand)

The source is parsed with `ast`, never imported or run. Safety nets, so a changed
upstream cannot slip through silently:
- the decorated instructions must be exactly the 151 opcodes in OPCODES, no duplicates;
- every "plain" body (one op call with the expected number of arguments, then an
  optional pc += 1|2) is translated mechanically;
- every other body must match the fingerprint of the py65 code it was hand-ported from
  (SPECIAL), and so must every py65 helper that src/lib.rs ports by hand (HELPERS) and
  the class-level constants and tables (CLASS_LEVEL).
Errors use sys.exit, never assert, so they also stop under `python -O`.
"""
import ast
import hashlib
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_SRC = ROOT / "reference/py65/devices/mpu6502.py"

# The 151 documented NMOS opcodes py65 implements.
OPCODES = frozenset(int(x, 16) for x in """
00 01 05 06 08 09 0a 0d 0e 10 11 15 16 18 19 1d 1e 20 21 24 25 26 28 29 2a 2c 2d 2e 30 31 35 36
38 39 3d 3e 40 41 45 46 48 49 4a 4c 4d 4e 50 51 55 56 58 59 5d 5e 60 61 65 66 68 69 6a 6c 6d 6e
70 71 75 76 78 79 7d 7e 81 84 85 86 88 8a 8c 8d 8e 90 91 94 95 96 98 99 9a 9d a0 a1 a2 a4 a5 a6
a8 a9 aa ac ad ae b0 b1 b4 b5 b6 b8 b9 ba bc bd be c0 c1 c4 c5 c6 c8 c9 ca cc cd ce d0 d1 d5 d6
d8 d9 dd de e0 e1 e4 e5 e6 e8 e9 ea ec ed ee f0 f1 f5 f6 f8 f9 fd fe""".split())

ADDR = {
    "ProgramCounter": "self.pc",
    "ZeroPageAddr": "self.zp(bus)",
    "ZeroPageXAddr": "self.zp_x(bus)",
    "ZeroPageYAddr": "self.zp_y(bus)",
    "IndirectXAddr": "self.ind_x(bus)",
    "IndirectYAddr": "self.ind_y(bus)",
    "AbsoluteAddr": "self.abs(bus)",
    "AbsoluteXAddr": "self.abs_x(bus)",
    "AbsoluteYAddr": "self.abs_y(bus)",
}
READ_OPS = {"ORA", "AND", "EOR", "ADC", "SBC", "LDA", "LDX", "LDY", "BIT", "STA", "STX", "STY"}
RMW_OPS = {"ASL", "LSR", "ROL", "ROR", "INCR", "DECR"}
BRANCH_OPS = {"BCL", "BST"}
FLAG_OPS = {"CLR", "SET"}
FLAGS = {"NEGATIVE", "OVERFLOW", "BREAK", "DECIMAL", "INTERRUPT", "ZERO", "CARRY"}

# opcode: (fingerprint of the py65 body, hand-ported Rust)
SPECIAL = {
    0x00: ("f0c5c0669f509f6f", "self.brk(bus);"),
    0x08: ("2a03975d36b1cd19", "self.st_push(bus, self.p | BREAK | UNUSED);"),
    0x20: ("dde0e386b3b4e846", "let ret = self.pc.wrapping_add(1); self.st_push_word(bus, ret); self.pc = self.word_at(bus, self.pc);"),
    0x28: ("7b6bf6ce6608546c", "self.p = self.st_pop(bus) | BREAK | UNUSED;"),
    0x40: ("d65c98aca3b7f0e7", "self.p = self.st_pop(bus) | BREAK | UNUSED; self.pc = self.st_pop_word(bus);"),
    0x48: ("99ac9c0099996584", "self.st_push(bus, self.a);"),
    0x4c: ("06a5a39c0fd35214", "self.pc = self.word_at(bus, self.pc);"),
    0x60: ("2b23fda3e8f5411f", "self.pc = self.st_pop_word(bus).wrapping_add(1);"),
    0x68: ("2cbb0d969c6e0d64", "self.a = self.st_pop(bus); self.flags_nz(self.a);"),
    0x6c: ("fc3902baba75d728", "let ta = self.word_at(bus, self.pc); self.pc = self.wrap_at(bus, ta);"),
    0x88: ("cf5f3c97c568c4e5", "self.y = self.y.wrapping_sub(1); self.flags_nz(self.y);"),
    0x8a: ("c8dbc657c519e6a2", "self.a = self.x; self.flags_nz(self.a);"),
    0x98: ("68cf52fdc6b1a860", "self.a = self.y; self.flags_nz(self.a);"),
    0x9a: ("ea98c1f9b029a620", "self.sp = self.x;"),
    0xa8: ("4ab69cda28f7b38a", "self.y = self.a; self.flags_nz(self.y);"),
    0xaa: ("0baa763cd3c5d5ad", "self.x = self.a; self.flags_nz(self.x);"),
    0xba: ("b6e40fa8bf02796b", "self.x = self.sp; self.flags_nz(self.x);"),
    0xc8: ("46f7cd13150e3c5c", "self.y = self.y.wrapping_add(1); self.flags_nz(self.y);"),
    0xca: ("e6964cb470df0696", "self.x = self.x.wrapping_sub(1); self.flags_nz(self.x);"),
    0xe8: ("65c1f28efec51738", "self.x = self.x.wrapping_add(1); self.flags_nz(self.x);"),
    0xea: ("d74ff0ee8da3b980", ""),
}

# py65 methods that src/lib.rs ports by hand: name -> fingerprint of the py65 source.
HELPERS = {
    "AbsoluteAddr": "a50f904f7d039859",
    "AbsoluteXAddr": "536660ade1071058",
    "AbsoluteYAddr": "254bf36495f26e4f",
    "BranchRelAddr": "1bd42153d270dbf1",
    "ByteAt": "a2588548fdd433d6",
    "FlagsNZ": "d93c94735d37445b",
    "ImmediateByte": "51fbc165e32d8654",
    "IndirectXAddr": "aad71306f10db577",
    "IndirectYAddr": "d7ed9bd9b3d21bf9",
    "ProgramCounter": "ab447d7acfafd977",
    "WordAt": "5d238d8d182dfb08",
    "WrapAt": "c8694b13c5c8ffba",
    "ZeroPageAddr": "4e5776114c1b148e",
    "ZeroPageXAddr": "566f7d480b3e4d96",
    "ZeroPageYAddr": "e376249c124bce66",
    "__init__": "828c24674f79d277",
    "inst_not_implemented": "a02bce1b439addd7",
    "irq": "e1d88cf5469903fa",
    "nmi": "99529cccc7a4efd4",
    "opADC": "f8589e3a5a40254c",
    "opAND": "f48648dc455b6dc0",
    "opASL": "ed0cb455f222c305",
    "opBCL": "f0cf2fa1cbd0c6a8",
    "opBIT": "3f615fe0db320102",
    "opBST": "44d8139f42be5bd2",
    "opCLR": "65266d4e985d6ff3",
    "opCMPR": "6c36d55084e2f9e3",
    "opDECR": "f4d34edb8d7c9e04",
    "opEOR": "ba45ef142a49934c",
    "opINCR": "7d0def7654164f26",
    "opLDA": "4ef038a20a41fd0e",
    "opLDX": "c89b0f225b8f4d9c",
    "opLDY": "5053399225486d32",
    "opLSR": "f059d1abfdd53aee",
    "opORA": "b009e4b97fc77365",
    "opROL": "b3f009f25776d292",
    "opROR": "86b718fb1c8cf2e1",
    "opSBC": "9ea4f22e57c05b3e",
    "opSET": "92215b51b34fcc73",
    "opSTA": "db110c28bbfeda3a",
    "opSTX": "8ba41fd5f64ea969",
    "opSTY": "d3427fdde9d28cfe",
    "reset": "75915c7b506e9710",
    "stPop": "6a93ebd59f222c99",
    "stPopWord": "7ec3587e572954a2",
    "stPush": "5bb2e5bd198652a4",
    "stPushWord": "03ba3700e2232535",
    "step": "7865f3d3b1f40722",
}

# Fingerprint of all class-level statements that are not methods (flags, vectors, widths, tables).
CLASS_LEVEL = "f9b001eeaea9384d"


class GenError(Exception):
    pass


def fp(node_or_nodes):
    nodes = node_or_nodes if isinstance(node_or_nodes, list) else [node_or_nodes]
    text = "\n".join(ast.unparse(n) for n in nodes)
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def mpu_class(tree):
    found = [n for n in tree.body if isinstance(n, ast.ClassDef) and n.name == "MPU"]
    if len(found) != 1:
        raise GenError("expected exactly one class MPU")
    return found[0]


def is_self_attr(node, attr=None):
    return (isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name)
            and node.value.id == "self" and (attr is None or node.attr == attr))


def decorator_info(func):
    if len(func.decorator_list) != 1:
        raise GenError(f"{func.name}: expected one @instruction decorator")
    d = func.decorator_list[0]
    if not (isinstance(d, ast.Call) and isinstance(d.func, ast.Name) and d.func.id == "instruction"
            and not d.args):
        raise GenError(f"{func.name}: decorator is not @instruction(name=…, mode=…, cycles=…)")
    kw = {}
    for k in d.keywords:
        if not isinstance(k.value, ast.Constant):
            raise GenError(f"{func.name}: decorator argument {k.arg} is not a constant")
        kw[k.arg] = k.value.value
    if set(kw) - {"name", "mode", "cycles", "extracycles"} or not {"name", "mode", "cycles"} <= set(kw):
        raise GenError(f"{func.name}: unexpected decorator arguments {sorted(kw)}")
    ex = kw.get("extracycles", 0)
    if not (isinstance(kw["cycles"], int) and isinstance(ex, int) and 0 <= kw["cycles"] <= 255 and 0 <= ex <= 255):
        raise GenError(f"{func.name}: bad cycle counts")
    return kw["name"], kw["mode"], kw["cycles"], ex


def plain_arm(op, body):
    """Rust for a body 'self.opXXX(args)' [+ 'self.pc += 1|2'], or None if it is not of that shape."""
    if not 1 <= len(body) <= 2:
        return None
    call = body[0]
    if not (isinstance(call, ast.Expr) and isinstance(call.value, ast.Call)
            and is_self_attr(call.value.func) and call.value.func.attr.startswith("op")
            and not call.value.keywords):
        return None
    step = None
    if len(body) == 2:
        s = body[1]
        if not (isinstance(s, ast.AugAssign) and is_self_attr(s.target, "pc") and isinstance(s.op, ast.Add)
                and isinstance(s.value, ast.Constant) and s.value.value in (1, 2)):
            return None
        step = s.value.value
    name = call.value.func.attr[2:]
    args = call.value.args

    def addr(a):
        if is_self_attr(a) and a.attr in ADDR:
            return ADDR[a.attr]
        raise GenError(f"opcode 0x{op:02x}: op{name} with unknown argument {ast.unparse(a)}")

    out = []
    if name in BRANCH_OPS or name in FLAG_OPS:
        if len(args) != 1 or not (is_self_attr(args[0]) and args[0].attr in FLAGS):
            raise GenError(f"opcode 0x{op:02x}: op{name} expects one flag argument")
        flag = args[0].attr
        out.append(f"self.op_{name.lower()}(bus, {flag});" if name in BRANCH_OPS
                   else f"self.op_{name.lower()}({flag});")
    elif name == "CMPR":
        if len(args) != 2 or not (is_self_attr(args[1]) and args[1].attr in ("a", "x", "y")):
            raise GenError(f"opcode 0x{op:02x}: opCMPR expects (address mode, register)")
        out.append(f"let reg = self.{args[1].attr}; let ad = {addr(args[0])}; self.op_cmpr(bus, ad, reg);")
    elif name in RMW_OPS:
        if len(args) != 1:
            raise GenError(f"opcode 0x{op:02x}: op{name} expects one argument")
        if isinstance(args[0], ast.Constant) and args[0].value is None:
            out.append(f"self.op_{name.lower()}(bus, None);")
        else:
            out.append(f"let ad = {addr(args[0])}; self.op_{name.lower()}(bus, Some(ad));")
    elif name in READ_OPS:
        if len(args) != 1:
            raise GenError(f"opcode 0x{op:02x}: op{name} expects one argument")
        out.append(f"let ad = {addr(args[0])}; self.op_{name.lower()}(bus, ad);")
    else:
        raise GenError(f"opcode 0x{op:02x}: unknown operation op{name}")
    if step:
        out.append(f"self.pc = self.pc.wrapping_add({step});")
    return " ".join(out)


def analyse(src):
    """Parse py65's source; return (table, fingerprints) or raise GenError."""
    cls = mpu_class(ast.parse(src))
    methods, insts, class_level = {}, {}, []
    for node in cls.body:
        if isinstance(node, ast.FunctionDef):
            if node.name.startswith("inst_0x"):
                try:
                    op = int(node.name[7:], 16)
                except ValueError:
                    raise GenError(f"bad instruction name {node.name}")
                if len(node.name) != 9 or op > 0xff:
                    raise GenError(f"bad instruction name {node.name}")
                if op in insts:
                    raise GenError(f"opcode 0x{op:02x} defined twice")
                insts[op] = node
            else:
                if node.name in methods:
                    raise GenError(f"method {node.name} defined twice")
                methods[node.name] = node
        else:
            class_level.append(node)

    fps = {"class_level": fp(class_level),
           "helpers": {n: fp(methods[n]) for n in HELPERS if n in methods},
           "special": {}}
    if set(insts) != OPCODES:
        missing = sorted(OPCODES - set(insts))
        extra = sorted(set(insts) - OPCODES)
        raise GenError(f"opcode set changed: missing {[hex(o) for o in missing]}, new {[hex(o) for o in extra]}")
    missing_helpers = sorted(set(HELPERS) - set(methods))
    if missing_helpers:
        raise GenError(f"py65 helpers missing: {missing_helpers}")

    table = {}
    for op in sorted(insts):
        func = insts[op]
        name, mode, cyc, ex = decorator_info(func)
        code = plain_arm(op, func.body)
        if code is None:
            if op not in SPECIAL:
                raise GenError(f"opcode 0x{op:02x}: body not understood, port it by hand:\n{ast.unparse(func)}")
            fps["special"][op] = fp(func.body)
            code = SPECIAL[op][1]
        elif op in SPECIAL:
            raise GenError(f"opcode 0x{op:02x} is listed as SPECIAL but py65 has a plain body")
        table[op] = (name, mode, cyc, ex, code)
    return table, fps


def check_fingerprints(fps):
    bad = []
    if fps["class_level"] != CLASS_LEVEL:
        bad.append("class-level constants/tables")
    bad += [f"helper {n}" for n, f in fps["helpers"].items() if HELPERS[n] != f]
    bad += [f"opcode 0x{o:02x}" for o, f in fps["special"].items() if SPECIAL[o][0] != f]
    if bad:
        raise GenError("py65 changed in code that is ported by hand: " + ", ".join(bad)
                       + ". Re-port src/lib.rs / SPECIAL by hand, then update the fingerprints"
                       " (--fingerprints).")


def render(table):
    head = ("// GENERATED by tools/gen_dispatch.py from py65's mpu6502.py. Do not edit by hand.\n"
            "// py65: Copyright (c) 2008-2026, Mike Naberezny and contributors (BSD-3-Clause, see LICENSE-py65).\n")
    d = [head, "#[allow(unused_imports)]\n"
         "use crate::{Bus, Mpu, BREAK, CARRY, DECIMAL, INTERRUPT, NEGATIVE, OVERFLOW, UNUSED, ZERO};\n\n",
         "impl Mpu {\n    #[inline(always)]\n    pub(crate) fn execute<B: Bus + ?Sized>(&mut self, bus: &mut B, op: u8) {\n",
         "        match op {\n"]
    for op in sorted(table):
        name, mode, _, _, code = table[op]
        d.append(f"            0x{op:02x} => {{ {code} }} // {name} {mode}\n")
    d.append("            // py65's inst_not_implemented: skip one more byte, 0 cycles.\n")
    d.append("            _ => { self.pc = self.pc.wrapping_add(1); }\n        }\n    }\n}\n")

    def arr(rows):
        return "[\n" + "".join("    " + ", ".join(rows[i:i + 16]) + ",\n" for i in range(0, 256, 16)) + "]"
    cyc = [str(table[o][2]) if o in table else "0" for o in range(256)]
    ext = [str(table[o][3]) if o in table else "0" for o in range(256)]
    mn = [f'"{table[o][0]}"' if o in table else '"???"' for o in range(256)]
    md = [f'"{table[o][1]}"' if o in table else '"imp"' for o in range(256)]
    t = [head, "//! Per-opcode tables, as in py65 (`cycletime`, `extracycles`, `disassemble`).\n\n",
         f"/// Base cycles per opcode (0 for the opcodes py65 does not implement).\npub const CYCLES: [u8; 256] = {arr(cyc)};\n\n",
         f"/// py65's extracycles: non-zero where a page crossing in the addressing mode costs one extra cycle\n"
         f"/// (2 on branches, where py65 counts the extra cycles itself).\npub const EXTRA: [u8; 256] = {arr(ext)};\n\n",
         f"/// Mnemonic per opcode (\"???\" where py65 has none).\npub const MNEMONIC: [&str; 256] = {arr(mn)};\n\n",
         f"/// py65 addressing-mode name per opcode (imp, imm, zpg, zpx, zpy, abs, abx, aby, inx, iny, ind, rel, acc).\n"
         f"pub const MODE: [&str; 256] = {arr(md)};\n"]
    return "".join(d), "".join(t)


def generate(src):
    table, fps = analyse(src)
    check_fingerprints(fps)
    return render(table)


def main(argv):
    mode = None
    if argv and argv[0] in ("--check", "--fingerprints"):
        mode = argv.pop(0)
    src = Path(argv[0] if argv else DEFAULT_SRC).read_text()
    try:
        if mode == "--fingerprints":
            _, fps = analyse(src)
            print(f'CLASS_LEVEL = "{fps["class_level"]}"')
            print("HELPERS =", {n: fps["helpers"][n] for n in sorted(fps["helpers"])})
            print("SPECIAL fingerprints =", {f"0x{o:02x}": f for o, f in sorted(fps["special"].items())})
            return 0
        dispatch, tables = generate(src)
    except GenError as e:
        print(f"gen_dispatch: {e}", file=sys.stderr)
        return 2
    files = {ROOT / "src/dispatch.rs": dispatch, ROOT / "src/tables.rs": tables}
    if mode == "--check":
        stale = [p.name for p, text in files.items() if p.read_text() != text]
        if stale:
            print(f"gen_dispatch: out of date: {', '.join(stale)} (run tools/gen_dispatch.py)", file=sys.stderr)
            return 1
        print(f"gen_dispatch: src/dispatch.rs and src/tables.rs match py65 ({len(OPCODES)} opcodes)")
        return 0
    for p, text in files.items():
        p.write_text(text)
    print(f"{len(OPCODES)} opcodes, {len(SPECIAL)} hand-ported")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
