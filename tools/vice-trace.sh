#!/bin/bash
# Compare when the CPU reaches some addresses in VICE and in c64run, cycle for cycle.
#
#   tools/vice-trace.sh [--regs] [--allow-empty] GAME.prg CYCLES ADDR [ADDR...]
#                                                       (addresses in hex: ff48 0810)
#
# $VICE_ARGS adds options to VICE's command line. VICE clocks its SID only with a sound
# device: for $D41C use VICE_ARGS="-sound -sounddev wav -soundarg /some/dir/out.wav".
# $C64RUN_ARGS adds options to c64run's (e.g. "--sid 6581" against VICE's "-sidmodel 0").
#
# --regs compares A, X and Y at each hit as well, from the program's start on (during
# the boot VICE's disk drive pulls the serial lines, which r65 does not have, and the
# KERNAL reads them at $DD00).
#
# VICE's monitor logs every hit of `trace exec ADDR` with its clock and raster position;
# `c64run --trace` prints the same (with A, X and Y). Prints the number of hits and the first one that
# differs. Needs x64sc (VICE). This is how r65's C64 timing was calibrated; the results
# are pinned in tests/vice_timing.rs.
set -euo pipefail
regs=0; allow_empty=0
while [ "${1:-}" = "--regs" ] || [ "${1:-}" = "--allow-empty" ]; do
    [ "$1" = "--regs" ] && regs=1 || allow_empty=1
    shift
done
prg=$1; cycles=$2; shift 2
here=$(cd "$(dirname "$0")/.." && pwd)
run=$here/target/release/c64run
(cd "$here" && cargo build --release -q --bin c64run)   # never compare against a stale build
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

args=()
for a in "$@"; do
    echo "trace exec $a" >> "$tmp/cmds"
    args+=(--trace "0x$a")
done
# shellcheck disable=SC2086 # VICE_ARGS is a list of options
x64sc -console -default -warp -sounddev dummy -autostartprgmode 1 +autostart-delay-random ${VICE_ARGS:-} \
    -moncommands "$tmp/cmds" -monlog -monlogname "$tmp/vice.log" \
    -limitcycles "$cycles" -autostart "$prg" >/dev/null 2>&1 || true
[ -s "$tmp/vice.log" ] || { echo "VICE wrote no monitor log" >&2; exit 1; }
# "#1 (Trace  exec ff48)  241/$0f1,  49/$31" and then ".C:ff48  48  PHA  - A:.. ...  2963632"
awk '/^#[0-9]+ \(Trace +exec / { split($5, l, "/"); split($6, c, "/"); line = l[1]; cyc = c[1]; next }
     /^\.C:/ && line != "" {
         a = x = y = "??"
         for (i = 2; i <= NF; i++) {
             if ($i ~ /^A:/) a = tolower(substr($i, 3)); else if ($i ~ /^X:/) x = tolower(substr($i, 3)); else if ($i ~ /^Y:/) y = tolower(substr($i, 3))
         }
         printf "%s clock %s line %s cycle %s a %s x %s y %s\n", substr($1, 4), $NF, line, cyc, a, x, y; line = ""
     }' \
    "$tmp/vice.log" > "$tmp/vice.txt"
# shellcheck disable=SC2086 # C64RUN_ARGS is a list of options
"$run" "$prg" --cycles "$cycles" ${C64RUN_ARGS:-} "${args[@]}" | sed -n 's/^trace \$//p' > "$tmp/r65.txt"

# VICE's exit status says nothing (1 at its cycle limit, 0 for a missing file): a run
# without a single hit is taken as a failure unless that is what was asked for
if [ ! -s "$tmp/vice.txt" ] && [ $allow_empty = 0 ]; then
    echo "VICE logged no hit at all (did it run the program?); --allow-empty accepts that" >&2
    exit 1
fi
# registers are compared from the program's start on (VICE types RUN at 2,955,749); before
# it VICE's disk drive pulls the serial lines, which r65 does not have
for f in "$tmp/vice.txt" "$tmp/r65.txt"; do
    awk -v regs=$regs '{ if (!regs || $3 <= 2955749) { sub(/ a .*/, "") } print }' "$f" > "$f.cut"
    mv "$f.cut" "$f"
done

echo "VICE: $(wc -l < "$tmp/vice.txt" | tr -d ' ') hits, c64run: $(wc -l < "$tmp/r65.txt" | tr -d ' ')"
if cmp -s "$tmp/vice.txt" "$tmp/r65.txt"; then
    echo "identical"
else
    echo "first difference (VICE, then c64run):"
    paste -d'\n' "$tmp/vice.txt" "$tmp/r65.txt" | awk 'NR % 2 == 1 { v = $0; next } v != $0 { print "  hit " NR / 2 ": " v; print "  hit " NR / 2 ": " $0; exit }'
    exit 1
fi
