#!/bin/bash
# Compare c64run's picture with VICE's at the same cycle count, with the same input.
#
#   tools/vice-compare.sh [OPTIONS] GAME.prg|DISK.d64 CYCLES [OUTDIR]
#
#   --input SCRIPT    c64run's input script, for both: joysticks, keys, text and pokes reach
#                     VICE at the same instruction (tools/vice-input.py; may be repeated)
#   --poke ADDR=VAL   bytes written at the program's start, for both (may be repeated)
#   --labels FILE     labels for the script's addresses
#   --disk D64        the disk in drive 8 of a GAME.prg, for both
#
# VICE runs with the random autostart delay off, so its start moment is fixed and
# c64run's default start matches it to the frame (a .d64 boots as VICE boots it; both run
# with seed 1). VICE gets its own copies of the program and the disk: it writes into the
# image, and a second run would then start from other data. Both pictures show the screen
# as it is at that cycle (lines above the beam from the current frame), so frame offset 0
# should win; offsets of one and two frames are shown as a check. Prints the differing
# pixels per offset and leaves the pictures, r65's input log and a difference image in
# OUTDIR; offsets before the program's start are left out (offset 0 must be there). Needs
# x64sc (VICE), ImageMagick and Python. Exit status: 0 when the best offset matches with no
# differing pixel, 1 for differences (or when an action found VICE elsewhere than r65), 2
# for errors.
set -euo pipefail
usage() { sed -n '2,/^set -euo/p' "$0" | sed '$d' >&2; exit 2; }
options=(); disk=(); args=()
while [ $# -gt 0 ]; do
    case $1 in
        --input|--poke|--labels|--disk)
            [ $# -ge 2 ] || usage
            options+=("$1" "$2")
            if [ "$1" = --disk ]; then disk=(--disk "$2"); fi
            shift 2 ;;
        -*) echo "unknown option $1" >&2; usage ;;
        *) args+=("$1"); shift ;;
    esac
done
[ ${#args[@]} -ge 2 ] && [ ${#args[@]} -le 3 ] || usage
prg=${args[0]}; cycles=${args[1]}; out=${args[2]:-$(mktemp -d)}
[ -f "$prg" ] || { echo "no such file: $prg" >&2; exit 2; }
mkdir -p "$out"
here=$(cd "$(dirname "$0")/.." && pwd)
run=$here/target/release/c64run
(cd "$here" && cargo build --release --locked -q --bin c64run)   # never compare against a stale build
frame=19656

rm -f "$out/vice.png" "$out/input.log"
status=0
"$run" "$prg" ${options[@]+"${options[@]}"} --cycles "$cycles" --input-log "$out/input.log" >/dev/null 2>"$out/r65.err" </dev/null || status=$?
# status 1 is a jam or a failed check: the run and its log are good
[ $status -lt 2 ] || { cat "$out/r65.err" >&2; exit 2; }
# r65's five pictures at the same time as VICE's; their exit statuses end up in files
(
    for k in -2 -1 0 1 2; do
        rm -f "$out/r65_$k.png"
        (
            status=0
            "$run" "$prg" ${options[@]+"${options[@]}"} --cycles "$((cycles + k * frame))" --shot "$out/r65_$k.png" \
                </dev/null >/dev/null 2>"$out/r65_$k.err" || status=$?
            echo $status > "$out/r65_$k.status"
        ) &
    done
    wait
) &
pictures=$!
vice=0
python3 -I "$here/tools/vice-input.py" "$out/input.log" "$prg" "$cycles" "$out/vice.png" ${disk[@]+"${disk[@]}"} || vice=$?
wait $pictures
[ $vice = 0 ] || exit $vice

# differing pixels per offset (-2..2), "" where c64run could not take the picture
ds=()
for k in -2 -1 0 1 2; do
    status=$(cat "$out/r65_$k.status"); rm -f "$out/r65_$k.status"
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
