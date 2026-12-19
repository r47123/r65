#!/usr/bin/env python3
"""Fetch Tom Harte's 6502 single-step tests and convert them for tests/harte.rs.

    python3 -I tools/harte.py            fetch what is missing, check, convert
    python3 -I tools/harte.py --pin      first use only: record the SHA-256 of every file

The tests (MIT, github.com/SingleStepTests/65x02, folder 6502/v1) are 256 JSON files with
10,000 tests each, 1.08 GB in all. They are not kept in this repo. Each file is downloaded
at a pinned commit, checked against tools/harte.sha256, converted in memory to a compact
binary (about 0.8 MB per opcode) and never written to disk as JSON.

The binaries go to $R65_HARTE_DIR, or ~/Library/Caches/r65/harte-<commit> (outside the
repository). The downloaded data is untrusted: run this with `python3 -I`; it is
only parsed as JSON and range-checked.

Binary format, little-endian: "R65HARTE" version(1) opcode(1) count(4), then per test
  state state ncycles(1) ncycles x (addr(2) value(1) write(1))
with state = pc(2) s a x y p nram(1) nram x (addr(2) value(1)): the initial state first,
then the final one.
"""
import concurrent.futures
import gzip
import hashlib
import json
import os
import struct
import sys
import urllib.request

COMMIT = "2f6980a2d95757486c7bee24355c360e40e2a224"
URL = "https://raw.githubusercontent.com/SingleStepTests/65x02/%s/6502/v1/%s.json"
HERE = os.path.dirname(os.path.abspath(__file__))
MANIFEST = os.path.join(HERE, "harte.sha256")
BIN_MANIFEST = os.path.join(HERE, "harte_bin.sha256")
TESTS_PER_FILE = 10000
VERSION = 1


def default_dir():
    d = os.environ.get("R65_HARTE_DIR")
    if d:
        return d
    return os.path.join(os.path.expanduser("~"), "Library", "Caches", "r65", "harte-" + COMMIT[:12])


def fail(msg):
    sys.stderr.write("harte.py: " + msg + "\n")
    sys.exit(1)


def byte(v, what):
    if type(v) is not int or not 0 <= v <= 0xFF:
        raise ValueError("%s out of range: %r" % (what, v))
    return v


def word(v, what):
    if type(v) is not int or not 0 <= v <= 0xFFFF:
        raise ValueError("%s out of range: %r" % (what, v))
    return v


def state(s):
    out = struct.pack("<H5B", word(s["pc"], "pc"), byte(s["s"], "s"), byte(s["a"], "a"),
                      byte(s["x"], "x"), byte(s["y"], "y"), byte(s["p"], "p"))
    ram = s["ram"]
    out += struct.pack("<B", byte(len(ram), "ram entries"))
    seen = set()
    for addr, value in ram:
        if addr in seen:
            raise ValueError("address listed twice: %r" % addr)
        seen.add(addr)
        out += struct.pack("<HB", word(addr, "address"), byte(value, "value"))
    return out


def convert(opcode, raw):
    tests = json.loads(raw)
    if type(tests) is not list or len(tests) != TESTS_PER_FILE:
        raise ValueError("expected %d tests" % TESTS_PER_FILE)
    out = [b"R65HARTE", struct.pack("<BBI", VERSION, opcode, len(tests))]
    for t in tests:
        out.append(state(t["initial"]))
        out.append(state(t["final"]))
        cycles = t["cycles"]
        out.append(struct.pack("<B", byte(len(cycles), "cycles")))
        for addr, value, kind in cycles:
            if kind not in ("read", "write"):
                raise ValueError("cycle type %r" % kind)
            out.append(struct.pack("<HBB", word(addr, "address"), byte(value, "value"), kind == "write"))
    return b"".join(out)


def download(name):
    req = urllib.request.Request(URL % (COMMIT, name), headers={"Accept-Encoding": "gzip", "User-Agent": "curl"})
    with urllib.request.urlopen(req, timeout=120) as r:
        data = r.read()
        if r.headers.get("Content-Encoding") == "gzip":
            data = gzip.decompress(data)
    return data


def one(args):
    opcode, want, out_dir = args
    name = "%02x" % opcode
    raw = download(name)
    got = hashlib.sha256(raw).hexdigest()
    if want is not None and got != want:
        raise ValueError("%s.json: SHA-256 is %s, pinned %s" % (name, got, want))
    binary = convert(opcode, raw)
    bins = read_bin_manifest()
    if bins is not None and hashlib.sha256(binary).hexdigest() != bins[opcode]:
        raise ValueError("%s.bin: converted file differs from tools/harte_bin.sha256" % name)
    part = os.path.join(out_dir, name + ".bin.part")
    with open(part, "wb") as f:
        f.write(binary)
    os.replace(part, os.path.join(out_dir, name + ".bin"))
    return opcode, got, len(raw), len(binary)


def read_manifest():
    pins = {}
    with open(MANIFEST) as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            digest, name = line.split()
            pins[int(name[:2], 16)] = digest
    if sorted(pins) != list(range(256)):
        fail("tools/harte.sha256 does not list all 256 files")
    return pins


def read_bin_manifest():
    """The pinned SHA-256 of each converted file, or None before it exists."""
    if not os.path.exists(BIN_MANIFEST):
        return None
    pins = {}
    with open(BIN_MANIFEST) as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            digest, name = line.split()
            pins[int(name[:2], 16)] = digest
    return pins


def cached_ok(path, want):
    """A converted file already on disk counts only if it has its pinned hash."""
    if not os.path.exists(path):
        return False
    with open(path, "rb") as f:
        if want is None or hashlib.sha256(f.read()).hexdigest() == want:
            return True
    sys.stderr.write("harte.py: %s differs from its pinned hash, fetching it again\n" % path)
    return False


def main():
    args = sys.argv[1:]
    pin = "--pin" in args
    if [a for a in args if a != "--pin"]:
        fail("usage: python3 -I tools/harte.py [--pin]")
    if pin and os.path.exists(MANIFEST):
        fail("tools/harte.sha256 exists; delete it first if the pinned commit changed")
    pins = None if pin else read_manifest()
    out_dir = default_dir()
    os.makedirs(out_dir, exist_ok=True)
    bins = read_bin_manifest() or {}
    todo = [op for op in range(256)
            if pin or not cached_ok(os.path.join(out_dir, "%02x.bin" % op), bins.get(op))]
    if not todo:
        print("all 256 files are in " + out_dir)
        return
    print("fetching %d files into %s" % (len(todo), out_dir))
    digests, total_raw, total_bin = {}, 0, 0
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        jobs = [(op, None if pin else pins[op], out_dir) for op in todo]
        for opcode, digest, n_raw, n_bin in pool.map(one, jobs):
            digests[opcode] = digest
            total_raw += n_raw
            total_bin += n_bin
            if sys.stdout.isatty():
                sys.stdout.write("\r%02x  %4d MB JSON -> %3d MB" % (opcode, total_raw >> 20, total_bin >> 20))
                sys.stdout.flush()
    print("%s%d MB of JSON checked, %d MB written" % ("\n" if sys.stdout.isatty() else "", total_raw >> 20, total_bin >> 20))
    if pin:
        with open(MANIFEST, "w") as f:
            f.write("# SHA-256 of github.com/SingleStepTests/65x02 6502/v1/*.json at commit\n# %s\n" % COMMIT)
            for op in range(256):
                f.write("%s  %02x.json\n" % (digests[op], op))
        print("pinned 256 files in tools/harte.sha256")


if __name__ == "__main__":
    main()
