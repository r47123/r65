#!/bin/bash
# Compare c64run's picture with VICE's at the same cycle count.
#
#   tools/vice-compare.sh GAME.prg|DISK.d64 CYCLES [OUTDIR]
#
# VICE runs with the random autostart delay off, so its start moment is fixed and
# c64run's default start matches it to the frame (a .d64 boots as VICE boots it; both run
# with seed 1). Both pictures show the screen as it is
# at that cycle (lines above the beam from the current frame), so frame offset 0 should
# win; offsets of one and two frames are shown as a check. Prints the differing pixels per
# offset and leaves the pictures and a difference image in OUTDIR; offsets before the
# program's start are left out (offset 0 must be there). Needs x64sc (VICE) and
# ImageMagick. Exit status: 0 when the best offset matches with no differing pixel, 1 for
# differences, 2 for errors.
set -euo pipefail
[ $# -ge 2 ] || { sed -n '2,/^set -euo/p' "$0" | sed '$d' >&2; exit 2; }
prg=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); cycles=$2
out=${3:-$(mktemp -d)}
mkdir -p "$out"
out=$(cd "$out" && pwd)
here=$(cd "$(dirname "$0")/.." && pwd)
run=$here/target/release/c64run
(cd "$here" && cargo build --release -q --bin c64run)   # never compare against a stale build
frame=19656

rm -f "$out/vice.png"   # VICE's exit status says nothing: only a fresh picture counts
# in OUTDIR: VICE leaves a monitor.log in its working directory
(cd "$out" && x64sc -console -default -warp -sounddev dummy -autostartprgmode 1 +autostart-delay-random -seed 1 \
    -limitcycles "$cycles" -exitscreenshot "$out/vice.png" -autostart "$prg" >/dev/null 2>&1) || true
[ -s "$out/vice.png" ] || { echo "VICE wrote no screenshot" >&2; exit 2; }

# differing pixels per offset (-2..2), "" where c64run could not take the picture
ds=()
for k in -2 -1 0 1 2; do
    c=$((cycles + k * frame))
    rm -f "$out/r65_$k.png"
    status=0
    "$run" "$prg" --cycles "$c" --shot "$out/r65_$k.png" >/dev/null 2>"$out/r65_$k.err" || status=$?
    # status 1 (a jam, a failed check) still takes the picture
    if [ $status -ge 2 ] || [ ! -s "$out/r65_$k.png" ]; then
        if [ "$k" = 0 ]; then cat "$out/r65_$k.err" >&2; exit 2; fi
        printf "frame %+d: no picture (%s)\n" "$k" "$(head -1 "$out/r65_$k.err")"
        ds+=("")
        continue
    fi
    d=$(magick "$out/vice.png" "$out/r65_$k.png" -alpha off -compose difference -composite \
        -colorspace gray -threshold 0 -format "%[fx:round(mean*w*h)]" info:)
    printf "frame %+d: %s differing pixels\n" "$k" "$d"
    ds+=("$d")
done
# the fewest differing pixels; offset 0 wins a tie
bestd=$(printf "%s\n" "${ds[@]}" | grep . | sort -n | head -1)
have=$(printf "%s\n" "${ds[@]}" | grep -c .)
ties=$(printf "%s\n" "${ds[@]}" | grep -cx "$bestd")
best=0
if [ "${ds[2]}" != "$bestd" ]; then
    for i in 0 1 3 4; do [ "${ds[$i]}" = "$bestd" ] && { best=$((i - 2)); break; }; done
fi
rm -f "$out/diff.png"
magick compare "$out/vice.png" "$out/r65_$best.png" "$out/diff.png" 2>/dev/null || true   # 1 = they differ
[ -s "$out/diff.png" ] || { echo "ImageMagick made no difference image" >&2; exit 2; }
if [ "$ties" -eq "$have" ] && [ "$have" -gt 1 ]; then
    echo "all $have offsets equal: $bestd differing pixels each (a still picture; pictures in $out)"
else
    echo "best: frame $best with $bestd differing pixels$([ "$ties" -gt 1 ] && echo ", tied with $((ties - 1)) other offset(s)") (pictures in $out)"
fi
[ "$bestd" = 0 ]
