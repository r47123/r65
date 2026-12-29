"""What picture.py and film.py share: the runs, the course, colours and fonts."""
import numpy as np
from PIL import Image, ImageDraw, ImageFont

BG, INK, SOFT = (21, 25, 31), (240, 240, 236), (166, 172, 180)
# the four fates: colour, name, shape of the end mark (so that colour is never alone)
FATES = {
    "log": ((217, 89, 38), "capsized on driftwood", "dot"),
    "bank": ((144, 133, 233), "capsized on a bank or rock", "square"),
    "time": ((214, 212, 200), "still upright when the time ran out", "ring"),
    "through": ((25, 158, 112), "through the finish", "triangle"),
}
START, FINISH = 46, 2632      # way of the kayak at the moment and at the finish line
LINES = 2700                  # map lines shown
FPS = 50.125                  # a PAL C64


def font(size, bold=False):
    try:
        return ImageFont.truetype("/System/Library/Fonts/Avenir Next.ttc", size, index=0 if bold else 7)
    except OSError:                           # not a Mac
        return ImageFont.load_default(size)


def runs(name):
    """[(fate, path)], path = one row per game frame: x, way, joystick, speed"""
    dt = np.dtype([("x", "<i2"), ("way", "<i2"), ("joy", "u1"), ("speed", "u1")])
    raw, out, at = np.fromfile(name + ".bin", dt), [], 0
    for line in open(name + ".txt"):
        if line[0] != "#":
            f = line.split()
            n = int(f[2])
            out.append(({"rock": "bank"}.get(f[1], f[1]), raw[at:at + n]))
            at += n
    assert at == len(raw)
    return out


def course(name):
    """The stitched course, map line 0 first."""
    return np.fromfile(name, np.uint8).reshape(-1, 320, 3)


def dim(rgb):
    """Night version, so that the paths carry the colour."""
    f = rgb.astype(float)
    grey = f @ [0.3, 0.59, 0.11]
    blue = (f[..., 2] > 200) & (f[..., 0] < 60)           # plain water
    out = np.array(BG) * 0.6 + (f * 0.45 + grey[..., None] * 0.55) * 0.30
    out[blue] = (17, 24, 40)
    return out


def dense(path, step=0.34):
    """The path as closely spaced points (x, way)."""
    p = np.stack([path["x"], path["way"]], 1).astype(float)
    # a pixel position is a rounded one: smooth it over five frames, the ends stay
    if len(p) > 8:
        q = np.pad(p, ((2, 2), (0, 0)), "edge")
        s = sum(q[i:len(q) - 4 + i] for i in range(5)) / 5
        s[0], s[-1] = p[0], p[-1]
        p = s
    d = np.hypot(*np.diff(p, axis=0).T)
    t = np.concatenate([[0], np.cumsum(d)])
    k = np.arange(0, t[-1] + step, step)
    return np.stack([np.interp(k, t, p[:, 0]), np.interp(k, t, p[:, 1])], 1)


def mark(d, x, y, fate, r, edge=BG):
    c, _, shape = FATES[fate]
    if shape == "dot":
        d.ellipse([x - r, y - r, x + r, y + r], fill=c, outline=edge)
    elif shape == "square":
        d.rectangle([x - r, y - r, x + r, y + r], fill=c, outline=edge)
    elif shape == "ring":
        d.ellipse([x - r, y - r, x + r, y + r], fill=BG, outline=c, width=max(2, r // 2))
    else:
        d.polygon([(x - r - 1, y + r), (x + r + 1, y + r), (x, y - r - 2)], fill=c, outline=edge)
