#!/bin/bash
# The pictures again: ./run.sh [random kayaks] [good players] [threads]
# 1000 and 100 on 4 threads take about 5 minutes; the default takes less.
# Needs acme, the C64 ROMs, python3 with numpy and Pillow; the film also needs ffmpeg.
set -e
cd "$(dirname "$0")"
n=${1:-100}; good=${2:-4}; threads=${3:-2}
./build.sh
(cd ../.. && cargo build --release --locked --bin c64run --example wildwasser)
k=../../target/release/examples/wildwasser
game=(build/wildwasser.prg build/labels.txt play.in 1 0)
mkdir -p out
"$k" course "${game[@]}" out/course1.rgb
# a path is right when c64run, given the same joystick, reaches the same memory
read -r _ name stop _ < <("$k" prove "${game[@]}" random 1 7 2750 out | grep PROVE)
../../target/release/c64run build/wildwasser.prg --input "out/$name.in" --cycles "$stop" --ram out/c64run.ram >/dev/null
cmp "out/$name.ram" out/c64run.ram && echo "$name: all 65536 bytes equal"
"$k" run "${game[@]}" random "$n" 1 2750 "$threads" out/random
"$k" run "${game[@]}" player "$good" 1 2750 "$threads" out/player
python3 picture.py out out
if command -v ffmpeg >/dev/null; then python3 film.py out random out/kayaks_film.mp4 1.5; fi
