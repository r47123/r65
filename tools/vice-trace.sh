#!/bin/bash
# Compare when the CPU reaches some addresses in VICE and in c64run, cycle for cycle.
#
#   tools/vice-trace.sh [--regs] [--allow-empty] [--keep DIR] [--disk DISK.d64]
#                       GAME.prg|DISK.d64 CYCLES ADDR [ADDR...]
#
# Addresses in hex (ff48 0810); 8:ADDR (8:e853) is one in the 1541's CPU, which needs a
# disk: a .d64 to start, or --disk for one in the drive while a .prg starts (VICE's -8,
# c64run's --disk). A drive hit is stamped with the C64 clock at which the drive was caught
# up, in both. The C64's hits are compared first, then the drive's.
#
# $VICE_ARGS adds options to VICE's command line (split at blanks, nothing else is
# interpreted: no quotes, no globs). VICE clocks its SID only with a sound
# device: for $D41C use VICE_ARGS="-sound -sounddev wav -soundarg /some/dir/out.wav".
# $C64RUN_ARGS adds options to c64run's, the same way (e.g. "--sid 6581" against VICE's
# "-sidmodel 0").
#
# Both machines run with seed 1 (VICE's -seed after the other options, c64run's default).
# Exit status: 0 identical, 1 different (or no hits), 2 for errors. --keep DIR keeps both
# traces (vice.txt, r65.txt, with the registers at every hit) and VICE's monitor log there.
#
# --regs compares A, X, Y, SP and P (B left out) at each hit as well, from the program's
# start on (the cycle c64run reports; before it the boot or a disk LOAD may read serial
# lines that the two machines drive differently).
#
# VICE's monitor logs every hit of `trace exec ADDR` with its clock and raster position;
# `c64run --trace` prints the same (with A, X, Y, SP and P). Prints the number of hits and the first one that
# differs. Needs x64sc (VICE). This is how r65's C64 timing was calibrated; the results
# are pinned in tests/vice_timing.rs.
set -euo pipefail
regs=0; allow_empty=0; keep=""; disk=""
while :; do
    case "${1:-}" in
        --regs) regs=1; shift ;;
        --allow-empty) allow_empty=1; shift ;;
        --keep) [ $# -ge 2 ] || { echo "--keep needs a directory" >&2; exit 2; }; keep=$2; shift 2 ;;
        --disk) [ $# -ge 2 ] && [ -f "$2" ] || { echo "--disk needs a disk image" >&2; exit 2; }
                disk=$(cd "$(dirname "$2")" && pwd)/$(basename "$2"); shift 2 ;;
        -*) echo "unknown option $1" >&2; exit 2 ;;
        *) break ;;
    esac
done
[ $# -ge 3 ] || { sed -n '2,/^set -euo/p' "$0" | sed '$d' >&2; exit 2; }
[ -f "$1" ] || { echo "no such file: $1" >&2; exit 2; }
[[ $2 =~ ^[0-9]+$ ]] || { echo "not a number of cycles: $2" >&2; exit 2; }
prg=$(cd "$(dirname "$1")" && pwd)/$(basename "$1"); cycles=$2; shift 2
here=$(cd "$(dirname "$0")/.." && pwd)
run=$here/target/release/c64run
(cd "$here" && cargo build --release -q --bin c64run)   # never compare against a stale build
tmp=$(mktemp -d)
finish() {
    if [ -n "$keep" ]; then mkdir -p "$keep" && cp "$tmp"/vice.txt "$tmp"/r65.txt "$tmp"/vice.log "$keep"/ 2>/dev/null || true; fi
    rm -rf "$tmp"
}
trap finish EXIT

read -r -a vice_args <<< "${VICE_ARGS:-}"
read -r -a run_args <<< "${C64RUN_ARGS:-}"
args=()
for a in "$@"; do
    [[ $a =~ ^(8:)?[0-9a-fA-F]{1,4}$ ]] || { echo "not an address in hex: $a" >&2; exit 2; }
    echo "trace exec $a" >> "$tmp/cmds"
    case $a in
        8:*) args+=(--trace "8:0x${a#8:}") ;;
        *) args+=(--trace "0x$a") ;;
    esac
done
# VICE writes to the disks it has (a SAVE goes into the .d64 file): it gets copies, so
# c64run starts from the same disk and the files given stay as they are
mkdir "$tmp/prg" "$tmp/disk"
cp "$prg" "$tmp/prg/"
vice_prg=$tmp/prg/$(basename "$prg")
if [ -n "$disk" ]; then
    cp "$disk" "$tmp/disk/"
    vice_args+=(-8 "$tmp/disk/$(basename "$disk")")
    run_args+=(--disk "$disk")
fi
# run in the temp dir: VICE leaves a monitor.log in its working directory
(cd "$tmp" && x64sc -console -default -warp -sounddev dummy -autostartprgmode 1 +autostart-delay-random -seed 1 \
    ${vice_args[@]+"${vice_args[@]}"} -moncommands "$tmp/cmds" -monlog -monlogname "$tmp/vice.log" \
    -limitcycles "$cycles" -autostart "$vice_prg" >/dev/null 2>&1) || true
[ -s "$tmp/vice.log" ] || { echo "VICE wrote no monitor log" >&2; exit 2; }
# "#1 (Trace  exec ff48)  241/$0f1,  49/$31" and then ".C:ff48  48  PHA  - A:.. ...  2963632";
# a drive hit: "#2 (Trace  exec e853)" and ".8:e853  AD 01 18  LDA $1801  - A:.. ...  2971928"
awk '/^#[0-9]+ \(Trace +exec / { split($5, l, "/"); split($6, c, "/"); line = l[1]; cyc = c[1]; hit = 1; next }
     /^\.(C|8):/ && hit {
         a = x = y = sp = "??"; p = -1
         for (i = 2; i <= NF; i++) {
             if ($i ~ /^A:/) a = tolower(substr($i, 3)); else if ($i ~ /^X:/) x = tolower(substr($i, 3)); else if ($i ~ /^Y:/) y = tolower(substr($i, 3))
             else if ($i ~ /^SP:/) { sp = tolower(substr($i, 4)); f = $(i + 1); p = 0
                 # NV-BDIZC, "." for clear; B (no flag in the register) left out, bit 5 set
                 for (k = 1; k <= 8; k++) if (k != 4 && substr(f, k, 1) != ".") p += 2 ^ (8 - k) }
         }
         if (substr($1, 2, 1) == "8") printf "8:%s clock %s a %s x %s y %s sp %s p %02x\n", substr($1, 4), $NF, a, x, y, sp, p
         else printf "%s clock %s line %s cycle %s a %s x %s y %s sp %s p %02x\n", substr($1, 4), $NF, line, cyc, a, x, y, sp, p
         hit = 0
     }' \
    "$tmp/vice.log" > "$tmp/vice.all"
# the C64's hits, then the drive's (VICE logs them as they come, c64run one after the other)
{ grep -v '^8:' "$tmp/vice.all" || true; grep '^8:' "$tmp/vice.all" || true; } > "$tmp/vice.txt"
# c64run's status 1 (a jam, a failed check) still leaves a trace to compare; 2 is an error
status=0
"$run" "$prg" --cycles "$cycles" ${run_args[@]+"${run_args[@]}"} "${args[@]}" > "$tmp/run.txt" 2> "$tmp/run.err" || status=$?
if [ $status -ge 2 ]; then cat "$tmp/run.err" >&2; exit 2; fi
started=$(sed -n 's/.*started after \([0-9]*\) cycles.*/\1/p' "$tmp/run.txt" | head -1)
[ -n "$started" ] || { echo "c64run did not say when the program started" >&2; exit 2; }
sed -n -e 's/^trace \$//p' -e 's/^trace 8:\$\([0-9a-f]*\) clock \([0-9]*\) drive [0-9]* /8:\1 clock \2 /p' "$tmp/run.txt" |
    # P as VICE shows it: B left out (it is no flag in the register), bit 5 set
    awk 'function hex(s) { return (index("0123456789abcdef", substr(s, 1, 1)) - 1) * 16 + index("0123456789abcdef", substr(s, 2, 1)) - 1 }
         { p = hex($NF); if (int(p / 16) % 2) p -= 16; if (int(p / 32) % 2 == 0) p += 32; $NF = sprintf("%02x", p); print }' > "$tmp/r65.txt"

# VICE's exit status says nothing (1 at its cycle limit, 0 for a missing file): a run
# without a single hit is taken as a failure unless that is what was asked for
if [ ! -s "$tmp/vice.txt" ] && [ $allow_empty = 0 ]; then
    echo "VICE logged no hit at all (did it run the program?); --allow-empty accepts that" >&2
    exit 1
fi
# registers are compared from the program's start on (the cycle c64run reports); --keep
# keeps the traces with all of them
for f in vice r65; do
    awk -v regs=$regs -v start="$started" '{ if (!regs || $3 <= start) { sub(/ a .*/, "") } print }' "$tmp/$f.txt" > "$tmp/$f.cmp"
done

echo "VICE: $(wc -l < "$tmp/vice.cmp" | tr -d ' ') hits, c64run: $(wc -l < "$tmp/r65.cmp" | tr -d ' ')"
if cmp -s "$tmp/vice.cmp" "$tmp/r65.cmp"; then
    echo "identical"
else
    echo "first difference (VICE, then c64run):"
    paste -d'\n' "$tmp/vice.cmp" "$tmp/r65.cmp" | awk 'NR % 2 == 1 { v = $0; next } v != $0 && !done { print "  hit " NR / 2 ": " v; print "  hit " NR / 2 ": " $0; done = 1 }' || true
    exit 1
fi
