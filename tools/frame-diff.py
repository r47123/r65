#!/usr/bin/env python3
"""Find the first frame at which two series of pictures part.

    python3 -I tools/frame-diff.py A B [--list] [--ignore X0-X1,Y0-Y1]...

A and B are two folders that `c64run --shots-every N DIR` wrote (a picture per frame,
f000150.png), from two builds of a program, two seeds or two input scripts; or two
pictures. Prints the first frame that is different, how many pixels and where (the box
around them, as x and y in the picture, and as character column and row when it lies in the
text window), and how many frames differ in all; --list names every one. --ignore leaves
out a part of the picture (a score, a clock).

Frames that only one folder has are named and count as different, unless one series is just
longer. Exit status: 0 when all common frames are the same, 1 when not, 2 for errors.
"""
import argparse
import os
import re
import struct
import sys
import zlib


def png(path):
    """(width, height, bytes per pixel, pixels) of a picture c64run wrote: 8 bits a channel,
    rows unfiltered or filtered."""
    with open(path, "rb") as f:
        data = f.read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path} is no PNG")
    at, packed, head = 8, b"", None
    while at + 8 <= len(data):
        n, kind = struct.unpack_from(">I4s", data, at)
        body = data[at + 8:at + 8 + n]
        at += n + 12
        if kind == b"IHDR":
            head = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            packed += body
    if head is None or head[2] != 8 or head[3] not in (2, 6) or head[6]:
        raise ValueError(f"{path}: not a picture as c64run writes it (8-bit RGB)")
    w, h, step = head[0], head[1], 3 if head[3] == 2 else 4
    raw, stride = zlib.decompress(packed), w * step
    above, out = bytes(stride), []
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
        above = bytes(row)
        out.append(above)
    return w, h, step, out


def difference(a, b, ignore):
    """The pixels (x, y) that differ, those in an ignored box left out."""
    with open(a, "rb") as f, open(b, "rb") as g:
        if f.read() == g.read():
            return []
    (w, h, s, one), (w2, h2, s2, two) = png(a), png(b)
    if (w, h) != (w2, h2):
        raise ValueError(f"{a} is {w}x{h}, {b} {w2}x{h2}")
    return [(x, y) for y in range(h) if s != s2 or one[y] != two[y] for x in range(w)
            if one[y][x * s:x * s + 3] != two[y][x * s2:x * s2 + 3]
            and not any(x0 <= x <= x1 and y0 <= y <= y1 for x0, x1, y0, y1 in ignore)]


def where(pixels):
    xs, ys = [p[0] for p in pixels], [p[1] for p in pixels]
    x0, x1, y0, y1 = min(xs), max(xs), min(ys), max(ys)
    text = f"{len(pixels)} pixel{'' if len(pixels) == 1 else 's'}, x {x0}-{x1}, y {y0}-{y1}"
    # VICE's picture: the 320x200 text window begins at 32, 35
    if x0 >= 32 and x1 < 352 and y0 >= 35 and y1 < 235:
        text += f" (columns {(x0 - 32) // 8}-{(x1 - 32) // 8}, rows {(y0 - 35) // 8}-{(y1 - 35) // 8})"
    return text


def frames(folder):
    found = {int(m[1]): os.path.join(folder, n) for n in os.listdir(folder) if (m := re.fullmatch(r"f(\d+)\.png", n))}
    if not found:
        raise ValueError(f"{folder} has no pictures f000000.png of --shots-every")
    return found


def run(a):
    ignore = []
    for t in a.ignore:
        m = re.fullmatch(r"(\d+)-(\d+),(\d+)-(\d+)", t)
        if not m:
            raise ValueError(f"--ignore wants X0-X1,Y0-Y1: {t}")
        ignore.append(tuple(map(int, m.groups())))
    if not os.path.isdir(a.a) and not os.path.isdir(a.b):
        d = difference(a.a, a.b, ignore)
        print(where(d) if d else "the same picture")
        return 1 if d else 0
    one, two = frames(a.a), frames(a.b)
    both = sorted(one.keys() & two.keys())
    if not both:
        raise ValueError("the two folders have no frame in common")
    end = min(max(one), max(two))
    lonely = sorted(f for f in one.keys() ^ two.keys() if f <= end)
    if lonely:
        print(f"only in one of the two: {len(lonely)} frames, the first {lonely[0]}")
    different = [(f, d) for f in both if (d := difference(one[f], two[f], ignore))]
    if not different:
        print(f"the same in all {len(both)} common frames ({both[0]}-{both[-1]})")
        return 1 if lonely else 0
    f, d = different[0]
    before = [x for x in both if x < f]
    print(f"first different: frame {f}{f' (the same up to {before[-1]})' if before else ''}: {where(d)}")
    print(f"  {one[f]}\n  {two[f]}")
    print(f"{len(different)} of {len(both)} common frames differ")
    if a.list:
        for f, d in different:
            print(f"frame {f}: {where(d)}")
    return 1


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("a")
    ap.add_argument("b")
    ap.add_argument("--list", action="store_true")
    ap.add_argument("--ignore", action="append", default=[])
    try:
        return run(ap.parse_args())
    except (OSError, ValueError, zlib.error) as e:
        print(f"frame-diff: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
