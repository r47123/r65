#!/bin/bash
# Test a C64 game without a window: play it by script, wait for its texts, keep a picture.
# Exit status 0 = the game was won. Needs acme and the C64 ROMs (see the README).
set -e
cd "$(dirname "$0")"
acme -f cbm -o stars.prg stars.asm
"${C64RUN:-../../target/release/c64run}" stars.prg --frames-after-start 300 --input play.in \
  --until-text "STARS 0 OF 5" --until-text "STARS 3 OF 5" --until-text "WELL DONE!" --shot won.png
