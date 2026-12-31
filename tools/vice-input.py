#!/usr/bin/env python3
"""Run a program in VICE with the input an r65 run had, each at the same instruction.

    python3 -I tools/vice-input.py LOG PROGRAM CYCLES OUT.png [--disk D64] [--seed N]
                                   [--vice-args "..."]

LOG is what `c64run PROGRAM --input SCRIPT --input-log LOG` wrote: every action the script
(or --poke) carried out, with the number of instructions done before it. VICE has no input
scripts, so it runs under its binary monitor here: stopped before the same instruction,
given the same joystick, keys, typed text or bytes, and let go again. Its raster line, cycle
and PC are compared with r65's at each stop; the first that is different ends the run,
because from there on the two did not do the same. VICE stops at CYCLES and leaves its
picture in OUT.png (tools/vice-compare.sh --input compares it).

The monitor listens on 127.0.0.1 only, on a random port, while VICE runs. It has no command
for held keys, and its one for joysticks holds the upper three lines of the port down as
well, so for these VICE saves its state, the keys and joysticks are changed in that file,
and VICE loads it again (which changes nothing else). PROGRAM and the disk are copied first: a program that
saves must not write into the caller's image. Needs x64sc (VICE 3.10).

Exit status: 0 when every action found VICE where r65 was, 1 when not, 2 for errors.
"""
import argparse
import os
import random
import re
import shlex
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time

# the binary monitor's commands
MEM_SET, CHECKPOINT_DELETE, REGISTERS, DUMP, UNDUMP = 0x02, 0x13, 0x31, 0x41, 0x42
ADVANCE, KEYBOARD_FEED, CONTINUE = 0x71, 0x72, 0xAA
STOPPED = 0x62
JOYSTICK, IO_SIMULATION = 1, 37   # devices in a joystick port
REG_PC, REG_LINE, REG_CYCLE = 3, 53, 54


class Failed(Exception):
    pass


def read_log(path):
    events = []
    with open(path) as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            k, clock, pc, raster, cycle, what, *values = line.split()
            if what == "disk":
                sys.exit(f"{path}: the run changed disks (cycle {clock}); VICE's binary monitor has "
                         "no command for that, so this run cannot be repeated in VICE here")
            events.append((int(k), int(clock), int(pc, 16), int(raster), int(cycle), what, values))
    return events


class Monitor:
    """A connection to VICE's binary monitor."""

    def __init__(self, port, process):
        end = time.time() + 20
        while True:
            try:
                self.sock = socket.create_connection(("127.0.0.1", port), timeout=60)
                break
            except OSError:
                if process.poll() is not None or time.time() > end:
                    raise Failed("VICE's monitor did not answer")
                time.sleep(0.005)
        self.file = self.sock.makefile("rb")
        self.request = 0

    def packet(self):
        head = self.file.read(12)
        if len(head) < 12:
            raise Failed("VICE ended before the last action (is CYCLES beyond it?)")
        _, _, n, kind, error, request = struct.unpack("<BBIBBI", head)
        return kind, error, request, self.file.read(n)

    def command(self, code, body=b""):
        self.request += 1
        self.sock.sendall(struct.pack("<BBIIB", 2, 2, len(body), self.request, code) + body)
        while True:
            _, error, request, answer = self.packet()
            if request == self.request:
                if error:
                    raise Failed(f"VICE's monitor refused command ${code:02x} (error ${error:02x})")
                return answer

    def wait_stopped(self):
        while self.packet()[0] != STOPPED:
            pass

    def advance(self, n):
        while n > 0:
            k = min(n, 65535)
            self.command(ADVANCE, struct.pack("<BH", 0, k))
            self.wait_stopped()
            n -= k

    def place(self):
        answer = self.command(REGISTERS, b"\0")
        regs, at = {}, 2
        for _ in range(struct.unpack_from("<H", answer)[0]):
            size, reg, value = struct.unpack_from("<BBH", answer, at)
            regs[reg] = value
            at += size + 1
        return regs[REG_PC], regs[REG_LINE], regs[REG_CYCLE]


def modules(data):
    """Where the parts of a VICE snapshot lie: name -> offset of its data."""
    at, found = 58, {}   # the file's own header
    while at + 22 <= len(data):
        size = struct.unpack_from("<I", data, at + 18)[0]
        if size < 22 or at + size > len(data):
            break
        found[bytes(data[at:at + 16]).rstrip(b"\0").decode("latin-1")] = at + 22
        at += size
    return found


def set_part(data, name, version, contents):
    """Write a part of a VICE snapshot, adding it when the file has none of this name."""
    at = modules(data).get(name)
    if at is None:
        data += struct.pack("<16sBBI", name.encode(), *version, 22 + len(contents)) + contents
    else:
        data[at:at + len(contents)] = contents


def hold(mon, held, d):
    """Hold these keys and joystick directions: `held` has r65's key matrix (one byte per
    port A line, low = pressed) and each joystick's bits (set = pressed)."""
    path = os.path.join(d, "held.vsf")
    name = os.fsencode(path)
    mon.command(DUMP, bytes([1, 1, len(name)]) + name)
    with open(path, "rb") as f:
        data = bytearray(f.read())
    if not {"KEYBOARD", "JOYPORT0", "JOYPORT1"} <= modules(data).keys():
        raise Failed("VICE's snapshot has no part for the keys or the joystick ports")

    def load():
        with open(path, "wb") as f:
            f.write(data)
        mon.command(UNDUMP, bytes([len(name)]) + name)

    cols = held["keys"]
    # the matrix both ways round: 16 numbers by port A line, 8 by port B line
    rows = [sum((~c >> b & 1) << a for a, c in enumerate(cols)) for b in range(8)]
    set_part(data, "KEYBOARD", (1, 0), struct.pack("<24I", *[~c & 0xFF for c in cols], *[0] * 8, *rows))
    # VICE 3.10 loads JOYSTICK0 into the second port and JOYSTICK1 into the third, so joystick
    # 2 is written into both (right too for a version that takes JOYSTICK1), with a joystick
    # in both ports. Joystick 1 is then held by the I/O simulation device in port 1, whose
    # part has all eight lines of the port and the two paddle lines
    for port in range(2):
        set_part(data, f"JOYPORT{port}", (0, 0), bytes([JOYSTICK]))
        set_part(data, f"JOYSTICK{port}", (1, 2), struct.pack("<H", held["joy2"]))
    load()
    if held["joy1"]:
        set_part(data, "JOYPORT0", (0, 0), bytes([IO_SIMULATION]))
        set_part(data, "JPIOSIM", (0, 1), bytes([~held["joy1"] & 0xFF, 0xFF, 0xFF, 0xFF]))
        load()


def act(mon, what, values, held, d):
    data = bytes(int(v, 16) for v in (values[1:] if what == "poke" else values))
    if what in ("joy1", "joy2", "keys"):
        held[what] = data if what == "keys" else data[0]
        hold(mon, held, d)
    elif what == "type":
        for i in range(0, len(data), 200):
            part = data[i:i + 200]
            mon.command(KEYBOARD_FEED, bytes([len(part)]) + part)
    elif what == "poke":
        a = int(values[0], 16)
        # side effects: yes, as a write of the CPU
        mon.command(MEM_SET, struct.pack("<BHHBH", 1, a, a + len(data) - 1, 0, 0) + data)
    else:
        raise Failed(f"an action this tool does not know: {what}")


def run(a, d):
    events = read_log(a.log)
    program = os.path.join(d, os.path.basename(a.program))
    shutil.copyfile(a.program, program)
    args = ["x64sc", "-console", "-default", "-warp", "-sounddev", "dummy", "-autostartprgmode", "1",
            "+autostart-delay-random", "-seed", str(a.seed), "-limitcycles", str(a.cycles),
            "-exitscreenshot", os.path.abspath(a.out)]
    if a.disk:
        shutil.copyfile(a.disk, os.path.join(d, "disk.d64"))
        args += ["-8", os.path.join(d, "disk.d64")]
    port = random.randint(40000, 60000)
    if events:
        commands = os.path.join(d, "commands")
        with open(commands, "w") as f:
            f.write(f"break exec 0 ffff\nignore 1 {events[0][0]:x}\n")
        args += ["-moncommands", commands, "-binarymonitor", "-binarymonitoraddress", f"ip4://127.0.0.1:{port}"]
    args += shlex.split(a.vice_args) + ["-autostart", program]
    vice = subprocess.Popen(args, cwd=d, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        if events:
            mon = Monitor(port, vice)
            mon.wait_stopped()
            mon.command(CHECKPOINT_DELETE, struct.pack("<I", 1))
            held = {"keys": bytes([0xFF] * 8), "joy1": 0, "joy2": 0}
            done = events[0][0]
            for k, clock, pc, raster, cycle, what, values in events:
                mon.advance(k - done)
                done = k
                at = mon.place()
                if at != (pc, raster, cycle):
                    print(f"parted before the action `{' '.join([what] + values)}` (instruction {k:,}, r65's clock "
                          f"{clock:,}): r65 at ${pc:04x}, line {raster}, cycle {cycle}; VICE at "
                          f"${at[0]:04x}, line {at[1]}, cycle {at[2]}")
                    return 1
                act(mon, what, values, held, d)
            mon.command(CONTINUE)
            mon.sock.close()
        vice.wait(timeout=600)
    finally:
        if vice.poll() is None:
            vice.kill()
            vice.wait()
    if not os.path.exists(a.out):
        raise Failed("VICE wrote no picture")
    n = len(events)
    if n:
        print(f"input: {n} action{'' if n == 1 else 's'} in VICE, each at r65's instruction, raster line and cycle")
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("log")
    ap.add_argument("program")
    ap.add_argument("cycles", type=int)
    ap.add_argument("out")
    ap.add_argument("--disk")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--vice-args", default="")
    # --vice-args takes a value that begins with a dash
    a = ap.parse_args(re.sub(r"\0--vice-args\0", "\0--vice-args=", "\0" + "\0".join(sys.argv[1:])).split("\0")[1:])
    a.out = os.path.abspath(a.out)
    if os.path.exists(a.out):
        os.remove(a.out)
    try:
        with tempfile.TemporaryDirectory() as d:
            return run(a, d)
    except (Failed, OSError, ValueError, subprocess.TimeoutExpired) as e:
        print(f"vice-input: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
