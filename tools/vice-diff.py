#!/usr/bin/env python3
"""Compare the whole C64 with VICE, and find the first instruction at which they part.

    python3 -I tools/vice-diff.py PROGRAM [--at K | --find [--from K0] [--cycles C]]
                                  [--seed N] [--disk D64] [--keep DIR]
                                  [--vice-args "..."] [--c64run-args "..."]

PROGRAM is a .prg or a .d64. Both machines start it the same way: a .prg with
`x64sc -autostartprgmode 1 +autostart-delay-random` (c64run's default), a .d64 from its
first file through LOAD"*",8,1 and RUN, with a 1541 that has the disk (c64run's default
for a .d64, at VICE's moment).

--vice-args and --c64run-args take one value with the extra options, in quotes when there
are several: `--c64run-args --collisions` and `--c64run-args="--collisions --old-cia"`.

--at K stops VICE after K instructions (counted from power-on) and runs c64run to the
clock VICE stopped at, then compares: the instruction count, the clock, PC, A, X, Y, SP,
the flags, all 64 KB of RAM (under the ROMs and I/O too), the colour RAM and the VIC's
registers (read from the chips in both, whatever $01 says), and the picture, pixel for
pixel (as it is at that moment: the lines above the beam from this frame). With the same
--seed in both (default 1, VICE's -seed) the power-on RAM is the same byte for byte, so
uninitialised memory compares too.

--find bisects between K0 (default: the instruction at which the program starts; c64run
cannot stop before that) and the instruction c64run reaches at --cycles C (default
30,000,000): it prints the last instruction at which the two machines agree and the first
at which they do not, with what differs. Machines can part and come together again (a
poll loop that sees an event one pass later), so it first probes --scan N evenly spaced
points (default 8) and bisects below the first that differs; a difference that opens and
closes between two scan points is missed (more points, or --from/--cycles, narrow it).
Each probe runs VICE (twice, side by side) and c64run from power-on: a few seconds.

VICE runs without a drive unless --disk is given or PROGRAM is a .d64 (then both have a
1541 with that disk),
and with its SID clocked (a wav device writing to /dev/null): without a sound device VICE
does not run its SID, and $D41B/$D41C read stale values. Needs x64sc (VICE 3.10).
--keep DIR keeps both machines' dumps of the last probe.
"""
import argparse
import os
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zlib

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
C64RUN = os.path.join(HERE, "target", "release", "c64run")
VIC_REGS = 0x2F
# the checkpoint's hit in VICE's monitor log (its start-up stop at $FCE2 prints a line too)
HIT = re.compile(r"^#\d+ \(Trace [^\n]*\n\.C:([0-9a-f]{4})\s+(.*?)\s+-\s+A:(\w\w) X:(\w\w) Y:(\w\w) "
                 r"SP:(\w\w) ([NV\-.BDIZC]{8})\s+(\d+)", re.M)


def vice_args(a, disk=None):
    v = ["x64sc", "-console", "-default", "-warp", "-jamaction", "1",
         "-autostartprgmode", "1", "+autostart-delay-random", "-seed", str(a.seed),
         "-sound", "-sounddev", "wav", "-soundarg", "/dev/null", "-soundwarpmode", "1"]
    v += ["-8", disk] if disk else ["-drive8type", "0"]
    return v + shlex.split(a.vice_args)


def c64run_args(a):
    c = ["--seed", str(a.seed)]
    if a.disk and not a.d64:   # a .d64 PROGRAM is in the drive already
        c += ["--disk", a.disk]
    return c + shlex.split(a.c64run_args)


def vice_at(a, k, d):
    """VICE stopped before its instruction k + 1: registers, clock, RAM, colour RAM, VIC.

    A checkpoint's commands cannot switch the monitor's bank (only a bank set before
    the run counts), so two VICE runs go side by side: one saves RAM (under the ROMs and
    I/O too), the other the I/O bank, from which colour RAM and the VIC are taken."""
    os.makedirs(d, exist_ok=True)
    runs = {}
    shot = os.path.join(d, "vice.png")
    if os.path.exists(shot):
        os.remove(shot)
    for bank in ("ram", "io"):
        out, log, cf = (os.path.join(d, f"vice_{bank}{x}") for x in (".bin", "_mon.log", "_cmds"))
        for f in (out, log):
            if os.path.exists(f):
                os.remove(f)
        cmds = [f"bank {bank}"]
        commands = [f'bsave \\"{out}\\" 0 0 ffff']
        if bank == "io":
            commands.append(f'screenshot \\"{shot}\\" 2')   # 2: a PNG
        else:
            commands.append("m 0000 3fff")   # pushes the hit's line out of the log's buffer
        # the last checkpoint (same hit) deletes all; VICE then runs on to -limitcycles
        # (a checkpoint's "quit" does not end it)
        for i, c in enumerate(commands + ["delete"], 1):
            cmds += ["trace exec 0 ffff", f"ignore {i} {k:x}", f'command {i} "{c}"']
        with open(cf, "w") as f:
            f.write("\n".join(cmds) + "\n")
        # each VICE run gets its own copy of the disk: a program that saves must not
        # write into the caller's image, nor into the other run's
        disk = a.disk or (a.program if a.d64 else None)
        own = None
        if disk:
            own = os.path.join(d, f"vice_{bank}.d64")
            shutil.copyfile(disk, own)
        args = vice_args(a, own) + ["-moncommands", cf, "-monlog", "-monlogname", log,
                               "-limitcycles", str(a.vice_limit), "-autostart", own if a.d64 else a.program]
        # in d: VICE leaves a monitor.log in its working directory
        runs[bank] = (subprocess.Popen(args, cwd=d, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                       stderr=subprocess.DEVNULL), out, log)

    def complete(bank):
        """Has this run written all it is there for (a PNG ends with its IEND part)?"""
        _, out, log = runs[bank]
        try:
            if os.path.getsize(out) != 0x10000:
                return False
            if bank == "io":
                return open(shot, "rb").read()[-8:-4] == b"IEND"
            return HIT.search(open(log, encoding="latin-1").read()) is not None
        except OSError:
            return False
    end = time.time() + 600
    try:
        # as soon as its files are there a VICE is done: the rest of its run is not needed
        while any(p.poll() is None and not complete(b) for b, (p, _, _) in runs.items()):
            if time.time() > end:
                return None
            time.sleep(0.02)
    finally:
        for p, _, _ in runs.values():
            if p.poll() is None:
                p.kill()
                p.wait()
    if not all(os.path.exists(f) and os.path.getsize(f) == 0x10000 for _, f, _ in runs.values()):
        return None
    if not os.path.exists(shot):
        sys.exit("VICE saved no picture")
    text = open(runs["ram"][2], encoding="latin-1").read()
    m = HIT.search(text)
    if not m:
        return None
    flags = sum(1 << (7 - i) for i, ch in enumerate(m.group(7)) if ch != ".")
    io = open(runs["io"][1], "rb").read()
    return {"k": k, "clock": int(m.group(8)), "pc": int(m.group(1), 16), "insn": m.group(2).strip(),
            "a": int(m.group(3), 16), "x": int(m.group(4), 16), "y": int(m.group(5), 16),
            "sp": int(m.group(6), 16), "p": flags, "ram": open(runs["ram"][1], "rb").read(),
            "color": io[0xD800:0xDC00], "vic": io[0xD000:0xD000 + VIC_REGS], "picture": picture(shot)}


def picture(path):
    """A PNG as (width, height, three bytes a pixel): 8 bits a channel or a palette."""
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        sys.exit(f"{path} is no PNG")
    at, packed, palette, head = 8, b"", b"", None
    while at + 8 <= len(data):
        n, kind = struct.unpack_from(">I4s", data, at)
        body = data[at + 8:at + 8 + n]
        at += n + 12
        if kind == b"IHDR":
            head = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            palette = body
        elif kind == b"IDAT":
            packed += body
    w, h, depth, colour, _, _, interlaced = head
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[colour]
    if (depth != 8 and colour != 3) or depth > 8 or interlaced:
        sys.exit(f"{path}: a kind of PNG this tool does not read")
    raw, stride, step = zlib.decompress(packed), (w * channels * depth + 7) // 8, max(1, channels * depth // 8)
    above, out = bytearray(stride), bytearray()
    for y in range(h):
        kind, row = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        for i in range(stride if kind else 0):
            left = row[i - step] if i >= step else 0
            up, corner = above[i], above[i - step] if i >= step else 0
            if kind == 1:
                guess = left
            elif kind == 2:
                guess = up
            elif kind == 3:
                guess = (left + up) // 2
            else:
                p = left + up - corner
                guess = min((abs(p - left), 0, left), (abs(p - up), 1, up), (abs(p - corner), 2, corner))[2]
            row[i] = (row[i] + guess) & 0xFF
        above = row
        if colour == 3:
            for x in range(w):
                bit = 8 - depth - x * depth % 8
                k = row[x * depth // 8] >> bit & ((1 << depth) - 1)
                out += palette[k * 3:k * 3 + 3]
        elif channels < 3:
            for x in range(w):
                out += row[x * channels:x * channels + 1] * 3
        elif channels == 4:
            for x in range(w):
                out += row[x * 4:x * 4 + 3]
        else:
            out += row
    return w, h, bytes(out)


def c64run_at(a, clock, d):
    os.makedirs(d, exist_ok=True)
    ram = os.path.join(d, "c64run_ram.bin")
    if os.path.exists(ram):
        os.remove(ram)
    shot = os.path.join(d, "c64run.png")
    args = [C64RUN, a.program, "--cycles", str(clock), "--ram", ram, "--shot", shot,
            "--peek", "io:0xd800:1024", "--peek", f"io:0xd000:{VIC_REGS}"] + c64run_args(a)
    out = subprocess.run(args, capture_output=True, text=True, errors="replace", timeout=600)
    text = out.stdout + out.stderr
    m = re.search(r"^ran (\d+) cycles .*?; (\d+) instructions", text, re.M)
    c = re.search(r"^cpu: pc \$(\w+) a \$(\w+) x \$(\w+) y \$(\w+) sp \$(\w+) p \$(\w+)", text, re.M)
    if not m or not c or not os.path.exists(ram):
        sys.exit("c64run gave no state: " + (text.strip().splitlines() or ["(no output)"])[-1])
    # --peek prints 16 bytes a row: put the rows back together by address
    mem = {}
    for at, row in re.findall(r"^peek \$(\w{4}): ([0-9a-f ]+)$", text, re.M):
        for i, b in enumerate(bytes.fromhex(row)):
            mem[int(at, 16) + i] = b

    def dump(base, n):
        if any(base + i not in mem for i in range(n)):
            sys.exit(f"c64run's dump of ${base:04x}-${base + n - 1:04x} is incomplete")
        return bytes(mem[base + i] for i in range(n))
    pc, a_, x, y, sp, p = (int(g, 16) for g in c.groups())
    # a halted CPU: VICE leaves the PC on the JAM, the chip (and r65) one past it
    jam = re.search(r"the CPU jammed at \$(\w{4})", text)
    if jam:
        pc = int(jam.group(1), 16)
    st = re.search(r"started after (\d+) cycles", text)
    return {"started": int(st.group(1)) if st else None, "k": int(m.group(2)), "clock": int(m.group(1)), "pc": pc, "a": a_, "x": x, "y": y,
            "sp": sp, "p": p, "ram": open(ram, "rb").read(),
            "color": dump(0xD800, 1024), "vic": dump(0xD000, VIC_REGS), "picture": picture(shot)}


def differences(v, r):
    """What differs between VICE's state and c64run's, as lines (empty = the same)."""
    out = []
    for key, what in (("k", "instructions"), ("clock", "clock")):
        if v[key] != r[key]:
            out.append(f"{what}: VICE {v[key]:,}, c64run {r[key]:,}")
    regs = [f"{n} ${v[n]:0{w}x}/${r[n]:0{w}x}" for n, w in (("pc", 4), ("a", 2), ("x", 2), ("y", 2), ("sp", 2))
            if v[n] != r[n]]
    if (v["p"] ^ r["p"]) & 0xCF:   # N V D I Z C (B and bit 5 are not flags in the register)
        regs.append(f"flags ${v['p']:02x}/${r['p'] & 0xff:02x}")
    if regs:
        out.append("registers (VICE/c64run): " + ", ".join(regs))
    for key, base, mask, what in (("ram", 0, 0xFF, "RAM"), ("color", 0xD800, 0x0F, "colour RAM"),
                                  ("vic", 0xD000, 0xFF, "VIC registers")):
        assert len(v[key]) == len(r[key]), f"{what}: {len(v[key])} bytes from VICE, {len(r[key])} from c64run"
        diff = [i for i, (x, y) in enumerate(zip(v[key], r[key])) if (x ^ y) & mask]
        if diff:
            show = ", ".join(f"${base + i:04x} {v[key][i] & mask:02x}/{r[key][i] & mask:02x}" for i in diff[:12])
            out.append(f"{what}: {len(diff)} bytes differ (VICE/c64run): {show}" + (" ..." if len(diff) > 12 else ""))
    (w, h, one), (w2, h2, two) = v["picture"], r["picture"]
    if (w, h) != (w2, h2):
        out.append(f"picture: VICE's is {w}x{h}, c64run's {w2}x{h2}")
    elif one != two:
        at = [i // 3 for i in range(0, len(one), 3) if one[i:i + 3] != two[i:i + 3]]
        xs, ys = [i % w for i in at], [i // w for i in at]
        x, y = at[0] % w, at[0] // w
        out.append(f"picture: {len(at)} pixels differ, x {min(xs)}-{max(xs)}, y {min(ys)}-{max(ys)}; the first at "
                   f"x {x}, y {y} (VICE/c64run): #{one[at[0] * 3:at[0] * 3 + 3].hex()}/#{two[at[0] * 3:at[0] * 3 + 3].hex()}")
    return out


def probe(a, k, d):
    v = vice_at(a, k, d)
    if v is None:
        sys.exit(f"VICE did not reach instruction {k:,} within {a.vice_limit:,} cycles")
    r = c64run_at(a, v["clock"], d)
    return v, r, differences(v, r)


def describe(v):
    return (f"instruction {v['k']:,} at clock {v['clock']:,}: PC ${v['pc']:04x} ({v['insn']}), "
            f"A ${v['a']:02x} X ${v['x']:02x} Y ${v['y']:02x} SP ${v['sp']:02x}")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("program")
    ap.add_argument("--at", type=int, metavar="K")
    ap.add_argument("--find", action="store_true")
    ap.add_argument("--from", dest="k0", type=int, metavar="K0")
    ap.add_argument("--cycles", type=int, default=30_000_000)
    ap.add_argument("--scan", type=int, default=8, metavar="N")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--disk")
    ap.add_argument("--keep")
    ap.add_argument("--vice-args", default="")
    ap.add_argument("--c64run-args", default="")
    # `--c64run-args --collisions`: argparse takes a value starting with `-` for an option,
    # so join the next word to the option as `--c64run-args=--collisions` does
    argv, rest = [], sys.argv[1:]
    while rest:
        w = rest.pop(0)
        if w in ("--vice-args", "--c64run-args") and rest:
            w += "=" + rest.pop(0)
        argv.append(w)
    a = ap.parse_args(argv)
    if (a.at is None) == (not a.find):
        ap.error("give --at K or --find")
    a.program = os.path.abspath(a.program)
    a.d64 = a.program.lower().endswith(".d64")
    if a.d64 and a.disk and os.path.abspath(a.disk) != a.program:
        ap.error("PROGRAM is a .d64 and in the drive already: leave out --disk")
    if a.disk:
        a.disk = os.path.abspath(a.disk)
    subprocess.run(["cargo", "build", "--release", "--locked", "-q", "--bin", "c64run"], cwd=HERE, check=True)
    with tempfile.TemporaryDirectory() as tmp:
        d = os.path.abspath(a.keep) if a.keep else tmp
        os.makedirs(d, exist_ok=True)
        if a.at is not None:
            a.vice_limit = max(a.cycles, 1) * 4   # generous: VICE stops at K anyway
            v, r, diff = probe(a, a.at, d)
            print(describe(v))
            print("\n".join(diff) if diff else "identical")
            return 1 if diff else 0
        a.vice_limit = a.cycles + 1_000_000
        end = c64run_at(a, a.cycles, d)
        hi = end["k"]
        lo = a.k0 if a.k0 is not None else c64run_at(a, end["started"] + 1, d)["k"]
        _, _, dl = probe(a, lo, d)
        if dl:
            print(f"already different at instruction {lo:,} (--from):\n" + "\n".join(dl))
            return 1
        first = lo
        points = sorted({lo + (hi - lo) * i // a.scan for i in range(1, a.scan)} | {hi})
        for i, k in enumerate(points, 1):
            v, _, dk = probe(a, k, d)
            print(f"  scan {i}/{len(points)}: instruction {k:,} (clock {v['clock']:,}) "
                  f"{'differs' if dk else 'agrees'}", flush=True)
            if dk:
                hi = k
                break
            lo = k
        else:
            print(f"identical at all {len(points)} points from instruction {first:,} to {hi:,} "
                  f"(clock {v['clock']:,})")
            return 0
        n = 0
        while hi - lo > 1:
            mid = (lo + hi) // 2
            n += 1
            _, _, dm = probe(a, mid, d)
            print(f"  probe {n}: instruction {mid:,} {'differs' if dm else 'agrees'}", flush=True)
            if dm:
                hi = mid
            else:
                lo = mid
        v0, _, _ = probe(a, lo, os.path.join(d, "last_agreeing"))
        v1, _, d1 = probe(a, hi, d)
        print("last agreeing:", describe(v0))
        print("first differing:", describe(v1))
        print("\n".join(d1))
        return 1


if __name__ == "__main__":
    sys.exit(main())
