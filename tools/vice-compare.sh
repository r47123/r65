#!/bin/bash
# Compare c64run's picture with VICE's at the same cycle count.
#
#   tools/vice-compare.sh GAME.prg CYCLES [OUTDIR]
#
# VICE runs with the random autostart delay off, so its start moment is fixed and
# c64run's default start matches it to the frame. Both pictures show the screen as it is
# at that cycle (lines above the beam from the current frame), so frame offset 0 should
# win; offsets of one and two frames are shown as a check. Prints the differing pixels per
# offset and leaves the pictures and a difference image in OUTDIR. Needs x64sc (VICE)
# and ImageMagick. Known one-pixel difference: VICE draws the 8565's grey dot where a
# colour register is written while the line is drawn.
set -euo pipefail
prg=$1; cycles=$2
out=${3:-$(mktemp -d)}
mkdir -p "$out"
here=$(cd "$(dirname "$0")/.." && pwd)
run=$here/target/release/c64run
(cd "$here" && cargo build --release -q --bin c64run)   # never compare against a stale build
frame=19656

rm -f "$out/vice.png"   # VICE's exit status says nothing: only a fresh picture counts
x64sc -console -default -warp -sounddev dummy -autostartprgmode 1 +autostart-delay-random \
    -limitcycles "$cycles" -exitscreenshot "$out/vice.png" -autostart "$prg" >/dev/null 2>&1 || true
[ -s "$out/vice.png" ] || { echo "VICE wrote no screenshot" >&2; exit 1; }

best=""; bestd=""
for k in -2 -1 0 1 2; do
    c=$((cycles + k * frame))
    "$run" "$prg" --cycles "$c" --shot "$out/r65_$k.png" >/dev/null
    d=$(magick "$out/vice.png" "$out/r65_$k.png" -alpha off -compose difference -composite \
        -colorspace gray -threshold 0 -format "%[fx:round(mean*w*h)]" info:)
    printf "frame %+d: %s differing pixels\n" "$k" "$d"
    if [ -z "$bestd" ] || [ "$d" -lt "$bestd" ]; then best=$k; bestd=$d; fi
done
magick compare "$out/vice.png" "$out/r65_$best.png" "$out/diff.png" 2>/dev/null || true
echo "best: frame $best with $bestd differing pixels (pictures in $out)"
