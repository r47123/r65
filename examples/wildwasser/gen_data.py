#!/usr/bin/env python3
"""WILDWASSER: rivers, flow field, chars, sprites, music -> data.asm (standard library only).

Rows count downstream from the start (row 0). A section is built around a racing line:
gates sit on it, rocks keep clear of it, the banks follow it. So every section can be done.
"""
import math
import random

# --- flow vectors (1/32 pixel per frame): index = fy * 5 + fx ---------------------------
FY = [-14, 6, 16, 26, 38, 50, 64]          # downstream speed, 0 = eddy
FX = [-20, -10, 0, 10, 20]
CLASS = [4, 0, 0, 1, 1, 2, 3]              # look: calm, ripples, fast, foam, eddy

W_BASE = 64                                # water chars, 8 per class (4 wide, 2 high)
C_FIN = 104                                # finish line (two rows)
C_GRASS = 128                              # everything from 128 on is solid
C_EDGE = 136                               # l straight, l upper, l lower, r straight, ...
C_ROCK = 144

T_GATE, T_RED, T_LOG, T_SPRAY, T_BOTTLE = 1, 2, 3, 4, 5

# name, seed, finish row, width min/max, gate spacing, rocks, logs, red gates, vmax,
# bottles, spray, seconds, colours (water, ripple, rock dark, rock light), bar colour
SECTIONS = [
    ("quiet valley", 5, 330, 23, 27, 22, 9, 5, 1, 46, 2, 2, 55, (6, 14, 9, 5), 0),
    ("the gorge", 12, 400, 17, 21, 19, 13, 9, 2, 56, 3, 5, 48, (6, 14, 9, 2), 0),
    ("the rapids", 33, 460, 20, 26, 17, 30, 13, 3, 70, 3, 11, 55, (6, 3, 11, 1), 15),
]
ROCKS = {2: (2, 2), 3: (3, 3), 4: (4, 4)}


def make_level(seed, fin, wmin, wmax, step, nrocks, nlogs, nred, vmax, nbottles, nspray):
    rng = random.Random(seed)
    n = fin + 70
    ph = [rng.uniform(0, 6.28) for _ in range(4)]
    cen, wid = [], []
    for r in range(n):
        w = (wmin + wmax) / 2 + (wmax - wmin) / 2 * math.sin(r / 23 + ph[0])
        amp = max(0.0, (40 - w) / 2 - 2.5)
        c = 20 + amp * (0.65 * math.sin(r / 37 + ph[1]) + 0.35 * math.sin(r / 17 + ph[2]))
        cen.append(c)
        wid.append(w)

    def smooth(vals):          # whole chars, one step at a time, at least 3 rows apart
        out, cur, hold = [], round(vals[0]), 3
        for v in vals:
            hold += 1
            t = round(v)
            if t != cur and hold >= 3:
                cur += 1 if t > cur else -1
                hold = 0
            out.append(cur)
        return out
    left = smooth([max(2, c - w / 2) for c, w in zip(cen, wid)])
    right = smooth([min(38, c + w / 2) for c, w in zip(cen, wid)])

    # gates on alternating sides, the racing line through them
    gates, side = [], rng.choice((-1, 1))
    r = 34
    while r < fin - 8:
        room = (right[r] - left[r]) / 2 - 4.6
        x = (left[r] + right[r]) / 2 + side * room * rng.uniform(0.35, 1.0)
        if gates:
            lim = (r - gates[-1][0]) * 0.42
            x = max(gates[-1][1] - lim, min(gates[-1][1] + lim, x))
        gates.append((r, x))
        side = -side if rng.random() < 0.85 else side
        r += step + rng.randint(-2, 3)
    knots = [(0, (left[0] + right[0]) / 2), (20, (left[20] + right[20]) / 2)] + gates
    knots += [(fin + 6, (left[fin] + right[fin]) / 2), (n, (left[n - 1] + right[n - 1]) / 2)]
    path = []
    for (r0, x0), (r1, x1) in zip(knots, knots[1:]):
        for r in range(r0, r1):
            t = (r - r0) / (r1 - r0)
            x = x0 + (x1 - x0) * (1 - math.cos(math.pi * t)) / 2
            path.append(max(left[r] + 2.5, min(right[r] - 2.5, x)))

    rocks, reds = [], []

    def fits(r, c, s, red):
        w, h = ROCKS[s]
        reach = 11 if red else 0
        for q in range(r - 1, r + h + 1):
            if c < left[q] or c + w > right[q]:
                return False
            if c - 2.7 < path[q] < c + w + 2.7:
                return False
        for q, x in gates:
            if r - 2 <= q <= r + h + 1 + reach and c - 4 < x < c + w + 4:
                return False
            if red and abs(q - (r + 9)) < 4:
                return False
        for (r2, c2, s2) in rocks:
            w2, h2 = ROCKS[s2]
            if r - 6 < r2 + h2 and r2 - 6 < r + h + reach and c - 4 < c2 + w2 and c2 - 4 < c + w:
                return False
        return True

    tries = 0
    while len(reds) < nred and tries < 60000:
        tries += 1
        r = rng.randint(50, fin - 25)
        if any(abs(r - q) < 60 for q, _ in reds):
            continue
        c = rng.randint(left[r], right[r])
        if fits(r, c, 4, True) and all(left[q] + 1 <= c and c + 5 <= right[q] for q in range(r, r + 14)):
            rocks.append((r, c, 4))
            reds.append((r, c))
    tries = 0
    while len(rocks) < nrocks + nred and tries < 60000:
        tries += 1
        s = rng.choice((2, 3, 3, 4))
        r = rng.randint(30, fin - 8)
        c = rng.randint(left[r], right[r])
        if fits(r, c, s, False) and not any(r0 - 2 < r + 4 and r < r0 + 16 and abs(c - c0) < 9 for r0, c0 in reds):
            rocks.append((r, c, s))

    # flow field: 20 cells of 2 chars, one line of cells per 4 rows
    flow = []
    for cr in range(n // 4 + 1):
        r = min(n - 1, cr * 4 + 2)
        l, rt = left[r], right[r]
        mid, half = (l + rt) / 2, (rt - l) / 2
        r2 = min(n - 1, r + 4)
        slope = ((left[r2] + right[r2]) - (l + rt)) / 2 / 4
        for cell in range(20):
            x = cell * 2 + 1
            rel = (x - mid) / half
            if abs(rel) >= 1:
                fy, fx = 6, -12 if rel > 0 else 12
            else:
                fy = max(6, vmax * 11.5 / (half ** 0.5 * 3.4) * (1 - rel * rel * 0.85))
                fx = slope * fy * 0.45     # less than the bend: the river carries you outwards
            for (rr, rc, s) in rocks:
                w, h = ROCKS[s]
                tail = {2: 0, 3: 5, 4: 9}[s]
                if rr + h - 2 <= r < rr + h + tail and rc - 0.6 < x < rc + w + 0.6:
                    fy, fx = -14, 0
                elif rr - 6 <= r < rr and rc - 1 < x < rc + w + 1:
                    fx = -14 if x < rc + w / 2 else 14
            iy = min(range(7), key=lambda i: abs(FY[i] - fy))
            if fy > 0:
                iy = max(1, iy)
            ix = min(range(5), key=lambda i: abs(FX[i] - fx))
            flow.append(iy * 5 + ix)

    # stamped chars: rocks, trees on the banks, start and finish
    stamps = []
    for (r, c, s) in rocks:
        w, h = ROCKS[s]
        for i in range(h):
            stamps.append((r + i, c, rock_first[s] + (h - 1 - i) * w, w))
    for sd in (0, 1):
        r = 0
        while r < n - 5:
            r += rng.randint(1, 5)
            a, b = (0, min(left[r:r + 4]) - 3) if sd == 0 else (max(right[r:r + 4]) + 1, 38)
            if b >= a and r < n - 5:
                c = rng.randint(a, b)
                for i in range(3):
                    stamps.append((r + i, c, C_TREE + (2 - i) * 2, 2))
                r += 3
    for i in range(2):
        stamps.append((fin + i, left[fin + i], C_FIN + i, 0x80 | (right[fin + i] - left[fin + i])))
    stamps.sort(key=lambda t: t[0])
    assert all(b[0] - a[0] < 200 for a, b in zip(stamps, stamps[1:]))

    def sx(ch):                # char position -> sprite x / 2, for a sprite centred there
        return int(round((ch * 8 + 12) / 2))
    spawns = []
    for i, (r, x) in enumerate(gates):
        spawns.append((r, T_GATE, sx(x), 11 if wmin > 18 else 10))
    for (r, c) in reds:
        spawns.append((r + 9, T_RED, sx(c + 2), 11))
    for _ in range(nlogs):
        r = rng.randint(45, fin - 15)
        spawns.append((r, T_LOG, sx(rng.uniform(left[r] + 2, right[r] - 2)), rng.choice((0, 1))))
    for _ in range(nbottles):
        r = rng.randint(60, fin - 30)
        off = rng.choice((-1, 1)) * rng.uniform(1.5, 3)
        spawns.append((r, T_BOTTLE, sx(max(left[r] + 2, min(right[r] - 2, path[r] + off))), 0))
    big = [k for k in rocks if k[2] >= 3]
    rng.shuffle(big)
    for (r, c, s) in big[:nspray]:
        spawns.append((r + ROCKS[s][1], T_SPRAY, sx(c + ROCKS[s][0] / 2), 0))
    spawns.sort()

    lb, rb = [], []
    for r in range(n):
        up, dn = min(n - 1, r + 1), max(0, r - 1)
        lt = 1 if left[up] > left[r] else 2 if left[dn] > left[r] else 0
        rt = 1 if right[up] < right[r] else 2 if right[dn] < right[r] else 0
        lb.append(left[r] | lt << 6)
        rb.append(right[r] | rt << 6)
    pathb = [sx(path[min(n - 1, cr * 4 + 2)]) for cr in range(n // 4 + 1)]
    return dict(n=n, left=lb, right=rb, path=pathb, flow=flow, stamps=stamps, spawns=spawns,
                gates=len(gates) + len(reds), rocks=len(rocks), reds=len(reds))


# --- chars: multicolour, '.' water, 'a' ripple (both behind sprites and never a hit),
#     'b' dark rock, 'c' light rock (both foreground, so $D01F reports them) -------------
def mc_bytes(rows):
    code = {'.': 0, 'a': 1, 'b': 2, 'c': 3}
    return [sum(code[ch] << (6 - 2 * i) for i, ch in enumerate(r)) for r in rows]


def cut(pic, w, h):            # picture (list of strings) -> chars, row by row
    out = []
    for y in range(h):
        for x in range(w):
            out += mc_bytes([pic[y * 8 + k][x * 4:x * 4 + 4] for k in range(8)])
    return out


def water():
    rng = random.Random(4)
    out = []
    for cls in range(5):
        g = [['.'] * 16 for _ in range(16)]
        if cls == 4:                       # eddy: a curl, two pixels wide so it reads at once
            for t in range(70):
                a = t / 70 * 3.6 * math.pi
                rad = 1 + a * 0.55
                x, y = 7.5 + rad * math.cos(a) * 0.9, 8 + rad * math.sin(a)
                if t % 14 < 11:
                    g[int(y) % 16][int(x) % 16] = 'a'
        else:                              # short streaks, never one above the other
            cols = list(range(16))
            rng.shuffle(cols)
            for x in cols[:(3, 7, 11, 16)[cls]]:
                y, ln = rng.randrange(16), (1, 4, 7, rng.randint(2, 5))[cls]
                for i in range(ln):
                    g[(y + i) % 16][(x + (1 if cls == 3 and i == 3 else 0)) % 16] = 'a'
                if cls == 0:
                    g[y][(x + 1) % 16] = 'a'
                if cls == 3:           # foam: a second, short one beside it
                    for i in range(rng.randint(1, 3)):
                        g[(y + 9 + i) % 16][x] = 'a'
        out += cut([''.join(r) for r in g], 4, 2)
    return out


def finish():
    return mc_bytes(["aa..", "aa..", "aa..", "aa..", "..aa", "..aa", "..aa", "..aa"]) * 2


def grass():
    rng = random.Random(9)
    out = []
    for v in range(8):
        g = [['c'] * 4 for _ in range(8)]
        for _ in range((1, 2, 2, 3, 3, 4, 5, 7)[v]):
            g[rng.randrange(8)][rng.randrange(4)] = 'b'
        out += mc_bytes([''.join(r) for r in g])
    return out


def edges():
    straight = ["ccb.", "ccba", "cbb.", "cbba", "ccb.", "cccb", "ccba", "ccb."]
    upper = ["cccb", "ccba", "ccb.", "cba.", "cb..", "ba..", "b...", "a..."]
    lower = ["a...", "b...", "ba..", "cb..", "cba.", "ccb.", "ccba", "cccb"]
    out = []
    for pic in (straight, upper, lower):
        out += mc_bytes(pic)
    for pic in (straight, upper, lower):
        out += mc_bytes([r[::-1] for r in pic])
    return out + [0] * 16


def rock(w, h, seed):
    rng = random.Random(seed)
    pw, ph = w * 4, h * 8
    g = [['.'] * pw for _ in range(ph)]
    bumps = [rng.uniform(-0.09, 0.09) for _ in range(8)]

    def rad(x, y):
        dx, dy = (x + 0.5 - pw / 2) / (pw / 2), (y + 0.5 - ph / 2) / (ph / 2)
        a = math.atan2(dy, dx)
        i = int((a + math.pi) / (2 * math.pi) * 8) % 8
        return math.hypot(dx, dy) + bumps[i], dx, dy
    for y in range(ph):
        for x in range(pw):
            d, dx, dy = rad(x, y)
            if d < 0.86:
                lit = -dx * 0.6 - dy + rng.uniform(-0.35, 0.35)
                g[y][x] = 'c' if lit > 0.12 else 'b'
            elif d < 1.02 and rng.random() < 0.75:
                g[y][x] = 'a'
    return cut([''.join(r) for r in g], w, h)


def tree():                    # a fir seen at an angle; '.' shows the water colour = shadow
    pic = ["cccccccc", "cccbbccc", "ccc.bccc", "cc.bbccc", "ccc.bbcc", "cc.bbbcc", "cc.bbbbc", "ccc.bbcc",
           "cc.bbbcc", "c..bbbbc", "c.bbbbbc", "cc..bbcc", "c..bbbbc", "c.bbbbbb", "..bbbbbb", "cc..bbbc",
           "c..bbbbc", "..bbbbbb", ".bbbbbbb", "ccc..ccc", "ccc..ccc", "ccc..ccc", "cccccccc", "cccccccc"]
    return cut(pic, 2, 3)


rock_first, chars_solid = {}, grass() + edges()
for size in (2, 3, 4):
    rock_first[size] = 128 + len(chars_solid) // 8
    chars_solid += rock(size, size, 20 + size)
C_TREE = 128 + len(chars_solid) // 8
chars_solid += tree()
assert len(chars_solid) <= 128 * 8


# --- sprites: 12 x 21 multicolour; k = $d025 (black), y = own colour, w = $d026 (white) --
def body(lean):
    rows = ["yy", "yy", "yy", "yyyy", "yyyy", "ywwy", "yyyy", "ykky", "kwwk", "kwwk", "ykky",
            "ykky", "yyyy", "ywwy", "yyyy", "yyyy", "yyyy", "yy", "yy"]
    g = []
    for i, r in enumerate(rows):
        off = int(round(lean * (9 - i) / 4.5))
        x = 6 - len(r) // 2 + off
        g.append('.' * x + r + '.' * (12 - x - len(r)))
    return ['.' * 12] + g + ['.' * 12]


def paddle(kind, solid):
    g = [['.'] * 12 for _ in range(21)]
    ly, ry = {0: (9, 9), 1: (14, 5), 2: (5, 14)}[kind]
    for x in range(12):
        y = round(ly + (ry - ly) * x / 11)
        g[y][x] = 'k'
    for yy, xs in ((ly, (0, 1)), (ry, (10, 11))):
        for d in (-1, 0, 1, 2):
            for x in xs:
                g[yy + d][x] = 'y'
    # body and paddle must never touch: else bit 0 of $D01E would always be set
    return [''.join('.' if solid[y][x] != '.' else g[y][x] for x in range(12)) for y in range(21)]


BODIES = [body(0), body(-1), body(1)]
UNION = [''.join('y' if any(b[y][x] != '.' for b in BODIES) else '.' for x in range(12)) for y in range(21)]


def hull(wide):
    rows = ["yy", "yy", "yyyy", "yyyy"] + ["yykkyy" if wide else "yyky"] * 11 + ["yyyy", "yyyy", "yy", "yy"]
    return ['.' * 12] + [r.center(12, '.') for r in rows] + ['.' * 12]


def pole():
    rows = ['.' * 12] + [("yy" if (i // 3) % 2 == 0 else "ww").center(12, '.') for i in range(16)]
    return rows + [".....kk.....", "....kkkk....", ".....kk.....", '.' * 12]


def splash(seed, n, rx, ry):
    rng = random.Random(seed)
    g = [['.'] * 12 for _ in range(21)]
    for _ in range(n):
        a, d = rng.uniform(0, 6.28), rng.uniform(0.3, 1)
        g[int(10 + ry * d * math.sin(a))][int(6 + rx * d * math.cos(a))] = rng.choice("wwy")
    return [''.join(r) for r in g]


def centred(rows):
    top = (21 - len(rows)) // 2
    return ['.' * 12] * top + rows + ['.' * 12] * (21 - top - len(rows))


SPRITES = [
    ("BLANK", ['.' * 12] * 21),
    ("BOAT", BODIES[0]), ("BOAT_L", BODIES[1]), ("BOAT_R", BODIES[2]),
    ("HULL_A", hull(False)), ("HULL_B", hull(True)),
    ("PAD", paddle(0, UNION)), ("PAD_L", paddle(1, UNION)), ("PAD_R", paddle(2, UNION)),
    ("POLE", pole()),
    ("LOG_A", centred(["..yyy.......", ".yykyyyyy...", "yykyyyykyyyy", "ykkyyyyyyykw", "yyykkkyyyykw",
                       ".yyyyykkkkww", "...kkyyyyyw.", ".....kkkk..."])),
    ("LOG_B", centred([".......yyy..", "...yyyyykyy.", "yyyykyyyykyy", "wkyyyyyyykky", "wkyyyykkkyyy",
                       "wwkkkkyyyyy.", ".wyyyyykk...", "...kkkk....."])),
    ("SPRAY_A", splash(1, 26, 5, 7)), ("SPRAY_B", splash(2, 26, 5.5, 9)), ("SPRAY_C", splash(3, 16, 5.9, 10)),
    ("BOTTLE", centred(["....kk......", "....yy......", "....yy......", "...yyyy.....", "..yywwyy....", "..ywwwyy....",
                        "..ywwwyy....", "..yywwyy....", "..yyyyyy....", "...kkkk....."])),
]
for b in BODIES:
    for nm, p in SPRITES:
        if nm.startswith("PAD"):
            assert not any(b[y][x] != '.' and p[y][x] != '.' for y in range(21) for x in range(12)), nm


def mc_sprite(art):
    code = {'.': 0, 'k': 1, 'y': 2, 'w': 3}
    assert len(art) == 21 and all(len(r) == 12 for r in art), art
    out = []
    for r in art:
        for b in range(3):
            out.append(sum(code[r[b * 4 + k]] << (6 - 2 * k) for k in range(4)))
    return out + [0]


# --- music (own tunes): one step per word, '.' = hold -----------------------------------
NOTE = {n: i for i, n in enumerate("c c# d d# e f f# g g# a a# b".split())}


def nidx(n):
    return 0 if n == '.' else 12 * (int(n[-1]) + 1) + NOTE[n[:-1]] - 24 + 1


def freq_table():
    f = [0] + [min(65535, round(440 * 2 ** ((24 + i - 70) / 12) * 16777216 / 985248)) for i in range(1, 80)]
    return [v & 255 for v in f], [v >> 8 for v in f]


def song(bass, lead):
    b, l = bass.split(), lead.split()
    assert len(b) == len(l) and len(b) * 2 < 255, (len(b), len(l))
    return [v for x, y in zip(b, l) for v in (nidx(x), nidx(y))] + [0xff]


SONG_TAL = song(
    "d2 . a2 . d3 . a2 .  g2 . d3 . g2 . b2 .  a2 . e3 . a2 . c#3 .  d2 . a2 . d3 . a2 . "
    "b2 . f#3 . b2 . a2 .  g2 . d3 . g2 . f#2 .  e2 . b2 . a2 . c#3 .  d2 . a2 . d2 . . . ",
    "d5 . f#5 a5 . f#5 d5 e5  g5 . b5 d6 . b5 g5 .  a5 . g5 e5 . c#5 e5 g5  f#5 . . a5 . . d5 . "
    "b4 d5 f#5 b5 . a5 f#5 .  g5 . b5 . d6 b5 g5 d5  e5 g5 . f#5 e5 . c#5 e5  d5 . . . a5 . . . ")
SONG_KLAMM = song(
    "e2 e3 . e2 b2 . e3 .  c3 c2 . c3 g2 . c3 .  d2 d3 . d2 a2 . d3 .  b2 b2 . f#2 b2 . d#3 . "
    "e2 e3 . e2 b2 . e3 .  a2 a3 . a2 e3 . a2 .  c3 g2 . c3 b2 . f#2 .  e2 e3 . b2 e2 . . . ",
    "e5 . b4 e5 g5 . f#5 e5  g5 . e5 c5 . e5 g5 .  f#5 . d5 a4 . d5 f#5 a5  d#5 . f#5 . b5 . a5 f#5 "
    "g5 . b5 . e6 . d6 b5  c6 . a5 e5 . a5 c6 .  b5 g5 e5 . f#5 d#5 b4 .  e5 . . b4 e5 . . . ")
SONG_SCHNELLE = song(
    "a2 a3 a2 a3 g2 g3 g2 g3  f2 f3 f2 f3 g2 g3 g2 g3  a2 a3 a2 a3 c3 c4 c3 b2  d3 d2 d3 d2 e2 e3 e2 g#2 "
    "f2 f3 f2 f3 c3 c4 c3 c4  g2 g3 g2 g3 a2 a3 a2 g2  f2 f3 d2 d3 e2 e3 g#2 e3  a2 a3 e2 a2 . . e2 g2 ",
    "a4 c5 e5 a5 . g5 e5 g5  a5 . f5 c5 d5 . b4 d5  e5 . a5 c6 b5 g5 e5 .  f5 a5 d6 . b5 g#5 e5 . "
    "c6 . a5 f5 g5 . e5 c5  d5 g5 b5 . c6 . a5 e5  f5 . a5 f5 e5 g#5 b5 d6  c6 . b5 a5 . . e5 . ")
JINGLE_CLEAR = song("d3 a2 d3 f#3 a3 d3 . .", "a5 f#5 a5 d6 . a5 d6 .")
JINGLE_OVER = song("a2 . g2 . f2 . d2 .", "f5 e5 d5 c5 a4 . d4 .")


def bytes_lines(label, data, per=32):
    out = [label] if label else []
    return out + ["  !byte " + ",".join(str(v & 255) for v in data[i:i + per]) for i in range(0, len(data), per)]


def main():
    out = ["; generated by gen_data.py -- do not edit", ""]
    out += [f"T_{k} = {v}" for k, v in (("GATE", T_GATE), ("RED", T_RED), ("LOG", T_LOG), ("SPRAY", T_SPRAY),
                                         ("BOTTLE", T_BOTTLE))]
    out += [f"SPR_{n} = 144 + {i}" for i, (n, _) in enumerate(SPRITES)]
    out += [f"NSPRITES = {len(SPRITES)}", f"NLEVELS = {len(SECTIONS)}", f"NSOLID = {len(chars_solid) // 8}",
            f"C_EDGE = {C_EDGE}", f"C_GRASS = {C_GRASS}", ""]
    out += bytes_lines("water_chars", water() + finish())
    out += ["water_end"]
    out += bytes_lines("solid_chars", chars_solid) + ["solid_end"]
    rng = random.Random(77)
    out += bytes_lines("grasstex", [C_GRASS + min(7, int(rng.expovariate(0.45))) for _ in range(160)], 40)
    out += ["sprite_data"]
    for name, art in SPRITES:
        out += bytes_lines(f"; {name}", mc_sprite(art), 64)
    out += bytes_lines("fl_fy", [FY[i // 5] for i in range(35)])
    out += bytes_lines("fl_fx", [FX[i % 5] for i in range(35)])
    out += bytes_lines("fl_char", [W_BASE + CLASS[i // 5] * 8 for i in range(35)])
    tabs = {}
    for li, (name, seed, fin, w0, w1, st, nr, nl, nred, vmax, nb, ns, secs, col, bar) in enumerate(SECTIONS):
        d = make_level(seed, fin, w0, w1, st, nr, nl, nred, vmax, nb, ns)
        print(f"{li + 1} {name}: {fin} rows, {d['gates']} gates ({d['reds']} red), {d['rocks']} rocks")
        p = f"lvl{li}_"
        out += bytes_lines(p + "left", d['left']) + bytes_lines(p + "right", d['right'])
        out += bytes_lines(p + "path", d['path']) + bytes_lines(p + "flow", d['flow'], 20)
        out += bytes_lines(p + "stamps", [v for r, c, ch, w in d['stamps'] for v in (r, c, ch, w)] + [255, 0, 0, 0])
        # after the last stamp nothing may match: the sentinel's width 0 marks the end
        out += bytes_lines(p + "spawn", [v for r, t, x, q in d['spawns'] for v in (r & 255, r >> 8, t, x, q)]
                           + [255, 255])
        out.append(f'{p}name !scr "{li + 1}: {name}", 0')
        for key in ("left", "right", "path", "flow", "stamps", "spawn", "name"):
            tabs.setdefault(key + "lo", []).append(f"<{p}{key}")
            tabs.setdefault(key + "hi", []).append(f">{p}{key}")
        sng = ("song_tal", "song_klamm", "song_schnelle")[li]
        for key, v in (("finlo", fin & 255), ("finhi", fin >> 8), ("time", f"${secs}"), ("c0", col[0]), ("c1", col[1]),
                       ("c2", col[2]), ("c3", 8 + col[3]), ("bar", bar), ("songlo", "<" + sng), ("songhi", ">" + sng),
                       ("tempo", (8, 7, 6)[li])):
            tabs.setdefault(key, []).append(str(v))
    out += [f"lv_{k} !byte " + ", ".join(v) for k, v in tabs.items()]
    lo, hi = freq_table()
    out += bytes_lines("notes_lo", lo) + bytes_lines("notes_hi", hi)
    for nm, s in (("song_tal", SONG_TAL), ("song_klamm", SONG_KLAMM), ("song_schnelle", SONG_SCHNELLE),
                  ("jingle_clear", JINGLE_CLEAR), ("jingle_over", JINGLE_OVER)):
        out += bytes_lines(nm, s)
    with open("data.asm", "w") as fh:
        fh.write("\n".join(out) + "\n")


if __name__ == "__main__":
    main()
