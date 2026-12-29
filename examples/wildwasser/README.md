# WILDWASSER: one moment, a thousand kayaks

WILDWASSER is a small kayak game for the C64, made to show what r65 can do. `main.rs` plays it to
one moment, copies the running machine as often as you like, steers every copy differently and
keeps the paths.

    ./run.sh              # 100 random kayaks, 4 good players: two to three minutes
    ./run.sh 1000 100 4   # the pictures in the main README: about 5 minutes on 4 threads

It writes `out/kayaks_by_fate.png`, `kayaks_by_number.png`, `kayaks_two_paddlers.png` and a film.

## How it works

- `C64` is `Clone`. One copy takes about 10 microseconds, so a program can simply try things out.
- `run_until_pc` stops the machine where the game reads the joystick. One step is one game frame.
- The game's own variables say where the kayak is and what it hit; their addresses come from
  acme's label file.
- **Random kayaks** hold a random direction for 8 to 40 frames, then another. **Good players** try
  each choice on a copy of the machine for 40 frames and keep the best; every tenth choice is random.
- Every kayak has its own random numbers from seed and number, so each one can be repeated alone.
  `prove` writes a kayak's joystick as a `c64run --input` script; `run.sh` replays one and compares
  all 64 KB of memory.

With seed 1, 0 of 1,000 random kayaks reached the finish and 60 of 100 good players did. That
describes these paddlers, not people.

## The game

Joystick in port 2: left and right paddle, up sprints, down brakes, fire rolls a capsized boat back
up while the hull is yellow. Go through the green gates; the red ones count only upstream.
`./build.sh run` opens it in VICE.

Known fault: at higher speed, trees and rocks in the upper part of the screen can jump for one
frame. It is the game's own; VICE shows it too.

## Licence

The game (`wildwasser.asm`, `gen_data.py`, `data.asm`, `play.in`, `build.sh`) was written by an AI
assistant from a short description. To the extent there is any copyright in it, it is given to the
public domain under [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/).
The programs around it (`main.rs`, `river.py`, `picture.py`, `film.py`, `run.sh`) have r65's licence.
