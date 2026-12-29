"""python3 film.py DATADIR RUNS OUT.mp4 [SPEED]: all kayaks at once, moving down the river.

Left the camera that goes with the leading group, right the whole river; SPEED game frames per film
frame / 0.6 (30 pictures a second, so 1.0 is about real time)."""
import subprocess
import sys
import numpy as np
from PIL import Image, ImageDraw
from river import *

SRC, NAME, OUT = sys.argv[1:4]
SPEED = float(sys.argv[4]) if len(sys.argv) > 4 else 1.0
W, H, Z = 1920, 1080, 4
VIEW = H // Z                                   # map lines the camera shows
land = course(f"{SRC}/course1.rgb")[:LINES + 100]
rs = runs(f"{SRC}/{NAME}")
N, end = len(rs), np.array([len(p) - 1 for _, p in rs])
fate = np.array([f for f, _ in rs])
T = end.max() + 1
xs = np.stack([np.concatenate([p["x"], np.full(T - len(p), p["x"][-1])]) for _, p in rs]).astype(float)
ws = np.stack([np.concatenate([p["way"], np.full(T - len(p), p["way"][-1])]) for _, p in rs]).astype(float)

# the camera: where most of those still under way are, a little ahead, never jumping
cam = np.zeros(T)
for t in range(T):
    on = end >= t
    cam[t] = np.percentile(ws[on, t], 70) if on.any() else cam[t - 1]
cam = np.maximum.accumulate(cam)
k = 90
cam = np.convolve(np.pad(cam, k, "edge"), np.ones(2 * k + 1) / (2 * k + 1), "valid") + 25
cam = cam.clip(VIEW / 2, LINES - VIEW / 2)

big = dim(land)
big = (big * 1.35).clip(0, 255)[::-1].astype(np.uint8)       # start at the bottom
L = len(big)
near = Image.fromarray(big).resize((320 * Z, L * Z), 0)
MH = H - 80
S = MH / LINES
small = Image.fromarray(big[L - LINES:]).resize((int(320 * S * 1.6), MH), Image.LANCZOS)   # wider than true
mx, my, sx = W - small.width - 40, 40, small.width / 320
trail_near = np.zeros((LINES + 100, 320), np.float32)

hull = [(0, -9), (2.4, -4), (2.6, 3), (0, 9), (-2.6, 3), (-2.4, -4)]
TX = 320 * Z + 50


def frame(t, over):
    top = cam[t] + VIEW / 2                      # map line at the upper edge
    y0 = int(round((L - top) * Z))
    im = Image.new("RGB", (W, H), BG)
    view = near.crop((0, y0, 320 * Z, y0 + H))
    d = ImageDraw.Draw(view, "RGBA")
    go = end >= t
    see = np.abs(ws[:, t] - cam[t]) < VIEW / 2 + 12
    for i in np.nonzero(see & ~go)[0]:           # where kayaks ended
        mark(d, xs[i, t] * Z, (top - ws[i, t]) * Z, fate[i], 6)
    for i in np.nonzero(see & go)[0]:
        a = max(0, t - 40)
        p = [(x * Z, (top - w) * Z) for x, w in zip(xs[i, a:t + 1:4], ws[i, a:t + 1:4])]
        if len(p) > 1:
            d.line(p, (255, 255, 255, 38), 3)
    for i in np.nonzero(see & go)[0]:
        x, y = xs[i, t] * Z, (top - ws[i, t]) * Z
        lean = (xs[i, t] - xs[i, max(0, t - 6)]) / 6 * 0.35
        c, s = np.cos(lean), np.sin(lean)
        d.polygon([(x + (u * c - v * s) * Z, y + (u * s + v * c) * Z) for u, v in hull], (255, 214, 92, 175), (60, 40, 0, 255))
    im.paste(view, (0, 0))
    d = ImageDraw.Draw(im)
    im.paste(small, (mx, my))
    for i in range(N):
        x, y = mx + xs[i, t] * sx, my + MH - ws[i, t] * S
        if go[i]:
            d.ellipse([x - 2, y - 2, x + 2, y + 2], (255, 214, 92))
        else:
            mark(d, x, y, fate[i], 2)
    y = my + MH - top * S
    d.rectangle([mx - 3, y, mx + small.width + 2, y + VIEW * S], None, INK, 2)
    d.text((TX, 60), f"{N:,} kayaks", INK, font(50, True))
    d.text((TX, 122), "one moment,", SOFT, font(28))
    d.text((TX, 158), "copied and steered", SOFT, font(28))
    d.text((TX, 194), "at random" if NAME.startswith("random") else "well, with mistakes", SOFT, font(28))
    d.text((TX, 270), f"{t / FPS:4.1f} s", INK, font(44, True))
    y = 360
    d.polygon([(TX + 14 + u * 1.6, y + 24 + v * 1.6) for u, v in hull], (255, 214, 92))
    d.text((TX + 42, y - 4), str(int(go.sum()) if not over else int((fate == "going").sum())), INK, font(40, True))
    d.text((TX + 42, y + 46), "under way", SOFT, font(24))
    short = {"log": "capsized on driftwood", "bank": "capsized on bank or rock", "time": "out of time", "through": "through the finish"}
    for j, f in enumerate(FATES):
        y = 470 + 105 * j
        mark(d, TX + 14, y + 24, f, 11)
        n = int(((fate == f) & (~go | over)).sum())
        d.text((TX + 42, y - 4), str(n), INK, font(40, True))
        d.text((TX + 42, y + 46), short[f], SOFT, font(24))
    d.text((TX, H - 100), "WILDWASSER, section 1", SOFT, font(24))
    d.text((TX, H - 66), "random seed 1", SOFT, font(24))
    return im


step = FPS / 30 * SPEED
ts = [0] * 30 + [int(t) for t in np.arange(0, T - 1, step)]
if __name__ == "__main__":
    if OUT.endswith(".png"):                    # one still, for a look
        frame(int(float(sys.argv[5]) * FPS), False).save(OUT)
        sys.exit()
    ff = subprocess.Popen(["ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", "30",
                           "-i", "-", "-c:v", "libx264", "-crf", "20", "-preset", "fast", "-threads", "2", "-pix_fmt", "yuv420p",
                           "-movflags", "+faststart", OUT], stdin=subprocess.PIPE)
    for t in ts:
        ff.stdin.write(frame(t, False).tobytes())
    last = frame(T - 1, True).tobytes()
    for _ in range(90):
        ff.stdin.write(last)
    ff.stdin.close()
    sys.exit(ff.wait())
