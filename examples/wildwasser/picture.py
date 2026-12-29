"""python3 picture.py DATADIR OUTDIR: the pictures and the numbers from the runs of kayaks."""
import sys
from collections import Counter
import numpy as np
from PIL import Image, ImageDraw
from river import *

SRC, OUT = sys.argv[1], sys.argv[2]
Z = 3                                   # picture pixels per C64 pixel
land = course(f"{SRC}/course1.rgb")[:LINES]


def blur(a):                            # thin lines, about 2 picture pixels wide
    for ax in (0, 1):
        a = 0.25 * np.roll(a, 1, ax) + 0.5 * a + 0.25 * np.roll(a, -1, ax)
    return a


def density(rs, fates=None):
    """How many kayaks came through each picture pixel, map line 0 first."""
    h, w = LINES * Z, 320 * Z
    n = np.zeros(h * w)
    for fate, p in rs:
        if fates is None or fate in fates:
            q = dense(p)
            x = (q[:, 0] * Z + 1).astype(int).clip(0, w - 1)
            y = (q[:, 1] * Z + 1).astype(int).clip(0, h - 1)
            n[np.unique(y * w + x)] += 1
    return blur(n.reshape(h, w))


def ground():
    return dim(land).repeat(Z, 0).repeat(Z, 1)


def by_fate(rs, strength):
    img = ground()
    dens = {f: density(rs, [f]) for f in FATES}
    total = sum(dens.values())
    colour = sum(dens[f][..., None] * np.array(FATES[f][0], float) for f in FATES) / np.maximum(total, 1e-9)[..., None]
    alpha = 1 - np.exp(-strength * total)
    # where many overlap it gets lighter, so that the busy lanes stay readable
    glow = np.clip(np.log1p(total) / np.log1p(total.max()), 0, 1)[..., None] ** 3 * 0.45
    colour = colour * (1 - glow) + 255 * glow
    return img * (1 - alpha[..., None]) + colour * alpha[..., None]


RAMP = np.array([(17, 24, 40), (23, 87, 172), (57, 135, 229), (134, 182, 239), (240, 246, 255)], float)


def level(n):                           # logarithmic, white from 40 kayaks on
    return np.clip(np.log1p(n) / np.log1p(40), 0, 1) * (len(RAMP) - 1)


def by_number(rs):
    n = density(rs)
    t = level(n)
    c = np.stack([np.interp(t, range(len(RAMP)), RAMP[:, k]) for k in range(3)], -1)
    a = np.clip(n * 1.5, 0, 1)[..., None]
    return ground() * (1 - a) + c * a


def finish(img, rs, r):
    """Array with map line 0 first -> picture with the start at the bottom and the end marks."""
    im = Image.fromarray(img[::-1].clip(0, 255).astype(np.uint8))
    d = ImageDraw.Draw(im)
    if r:
        for f in ("time", "bank", "log", "through"):
            for fate, p in rs:
                if fate == f:
                    mark(d, p["x"][-1] * Z, LINES * Z - p["way"][-1] * Z, f, r)
    return im


def fold(im, rs, title, lines, legend, file, parts=3, count=True):
    """The long river cut into columns, start at the bottom left."""
    h, gap, top, m = im.height // parts, 130, 330, 80
    W = parts * im.width + (parts - 1) * gap + 2 * m + (110 if count else 0)
    o = Image.new("RGB", (W, top + h + 120), BG)
    d = ImageDraw.Draw(o)
    d.text((m, 44), title, INK, font(64, True))
    for i, l in enumerate(lines):
        d.text((m, 132 + 44 * i), l, SOFT, font(31))
    x = m
    for f, t in legend:
        if isinstance(f, int):
            c = tuple(int(np.interp(level(f), range(len(RAMP)), RAMP[:, k])) for k in range(3))
            d.rectangle([x, 270, x + 40, 298], fill=c)
            x += 52
        elif f:
            mark(d, x + 12, 283, f, 11)
            x += 36
        d.text((x, 262), t, INK, font(31))
        x += d.textlength(t, font(31)) + 60
    ends = np.array([p["way"].max() for _, p in rs])
    for i in range(parts):
        x = m + i * (im.width + gap)
        o.paste(im.crop((0, im.height - (i + 1) * h, im.width, im.height - i * h)), (x, top))
        if count:
            for w in range(0, LINES, 150):
                y = im.height - w * Z - (parts - 1 - i) * h
                if 0 <= y - 20 and y <= h and w >= START:
                    n = int((ends >= w).sum())
                    d.line([x + im.width + 6, top + y, x + im.width + 20, top + y], SOFT, 2)
                    d.text((x + im.width + 26, top + y - 19), str(n), INK, font(28, True))
        tag = ["Start at the bottom: one moment, one machine", "Continues from the top of the first column", "Continues from the top of the second column"][i]
        d.text((x, top + h + 22), tag, SOFT, font(28))
    o.save(f"{OUT}/{file}")
    print(file, o.size)


def numbers(name, rs):
    n = len(rs)
    c = Counter(f for f, _ in rs)
    print(f"\n{name}: {n} kayaks: " + ", ".join(f"{c[f]} {FATES[f][1]}" for f in FATES))
    ends = np.array([p["way"].max() for _, p in rs])
    dead = np.array([f in ("log", "bank") for f, _ in rs])
    print("   way    there  capsize here  share   (driftwood / bank or rock)")
    for w in range(0, FINISH, 150):
        here = (ends >= w) & (ends < w + 150)
        k = here & dead
        lg = sum(1 for (f, _), h in zip(rs, k) if h and f == "log")
        there = (ends >= w).sum()
        print(f"{w:6}  {there:6}  {k.sum():6}      {100 * k.sum() / max(there, 1):5.1f} %   ({lg} / {k.sum() - lg})")
    return c


if __name__ == "__main__":
    rnd = runs(f"{SRC}/random")
    c = numbers("random", rnd)
    N = len(rnd)
    key = [(f, f"{c[f]} {FATES[f][1]}") for f in FATES]
    note = "Small numbers beside the river: how many kayaks got that far."
    how = "Each holds a random direction for 8 to 40 frames (0.2 to 0.8 s), then another one. A path ends at the first capsize. Seed 1."
    head = f"The course is stitched from the game's own screens (WILDWASSER, section 1, quiet valley). {note}"
    fold(finish(by_fate(rnd, 0.42), rnd, 5), rnd, f"{N:,} futures of one moment", [how, head], key, "kayaks_by_fate.png")
    fold(finish(by_number(rnd), rnd, 0), rnd, f"Where {N:,} random kayaks go", [how, head],
         [(None, "Kayaks that passed this point:"), (1, "1"), (4, "4"), (12, "12"), (40, "40 or more")], "kayaks_by_number.png")
    try:
        good = runs(f"{SRC}/player")
    except FileNotFoundError:
        sys.exit()
    g = numbers("good player", good)
    k = min(100, len(good))
    a, b = rnd[:k], good[:k]
    ims = [finish(by_fate(r, 0.9), r, 7) for r in (a, b)]
    ims = [i.resize((i.width // 2, i.height // 2), Image.LANCZOS) for i in ims]
    h, w, m = ims[0].height // 3, ims[0].width, 60
    o = Image.new("RGB", (6 * w + 4 * 30 + 110 + 2 * m, h + 330), BG)
    d = ImageDraw.Draw(o)
    d.text((m, 34), "The same moment, two kinds of paddler", INK, font(56, True))
    x = m
    for f in FATES:
        mark(d, x + 10, 136, f, 9)
        d.text((x + 30, 117), FATES[f][1], INK, font(27))
        x += 30 + d.textlength(FATES[f][1], font(27)) + 50
    for s, (im, r, t) in enumerate(zip(ims, (a, b), (
            f"{k} random kayaks", f"{k} good players with small mistakes (every tenth choice is random)"))):
        x0 = m + s * (3 * w + 60 + 110)
        cc = Counter(f for f, _ in r)
        d.text((x0, 176), t, INK, font(34, True))
        d.text((x0, 222), ", ".join(f"{cc[f]} {n}" for f, n in
               (("through", "through"), ("log", "on driftwood"), ("bank", "on a bank or rock"), ("time", "out of time"))), SOFT, font(27))
        for i in range(3):
            o.paste(im.crop((0, im.height - (i + 1) * h, w, im.height - i * h)), (x0 + i * (w + 30), 270))
    d.text((m, h + 284), f"Each river is cut into three columns: start at the bottom left, finish at the top right. Seed 1, kayaks 0 to {k - 1} of each.", SOFT, font(24))
    o.save(f"{OUT}/kayaks_two_paddlers.png")
    print("kayaks_two_paddlers.png", o.size)
