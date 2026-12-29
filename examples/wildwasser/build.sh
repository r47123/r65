#!/bin/bash
# Builds the game: gen_data.py (rivers, chars, sprites, music) -> data.asm -> acme -> build/wildwasser.prg
#   ./build.sh run     also opens it in VICE
set -e
cd "$(dirname "$0")"
mkdir -p build
python3 gen_data.py
acme -f cbm -l build/labels.txt -o build/wildwasser.prg wildwasser.asm
echo "OK: build/wildwasser.prg ($(wc -c < build/wildwasser.prg | tr -d ' ') bytes)"
if [ "$1" = run ]; then x64sc -autostart "$PWD/build/wildwasser.prg"; fi
