# The explorer's demo puzzle

CORRIDORS is a tiny puzzle (`corridors.asm`): walk from the left square to the right one
and be there with the key and the lamp. The floor falls behind you. Two descriptions of it:

```sh
cargo run --release --locked --bin explore -- examples/explore/flat.txt    # the rules alone
cargo run --release --locked --bin explore -- examples/explore/c64.txt     # played with the joystick
```

Both find the same: 343 states, a shortest way of 26 steps, and 282 states from which the
puzzle can't be won any more. (An independent model of the puzzle in Python agrees.)

**What to write down.** Which program, how a step is made, what the player can do, which
bytes make up a state, and what counts as won. No rule of the game: the program's own code
is run. `explore --help` lists every line a description can have.

**Flat or whole machine.** `machine flat` calls a routine in 64 KB of memory without any
chips: hundreds of thousands of steps a second, but the game must have its rules in a
routine of their own. `machine c64` runs the whole computer: about 2,000 short steps a second,
and any program will do. There the place named in `step to` must be one the CPU passes once
in each frame, so behind the loop that waits for the raster line, not in it.

**Did I forget a byte?** Write `state auto` and the explorer adds what matters itself (flat
only), or see it complain:

```sh
explore examples/explore/flat.txt --without have     # exit status 4, and it names `have`
```

**Watch the way.** `--script way.in` writes it as an input script for c64run:

```sh
explore examples/explore/c64.txt --script way.in
c64run examples/explore/corridors.prg --input way.in --frames 400 --shot won.png
```

**What an answer means.** "Can't be reached" is only said after a complete search, and it
is about the puzzle as described: these inputs, once per step, from this start. Bytes under
`ignore` are your promise; random ways only sample it.

The puzzle is assembled with `acme -f cbm -o corridors.prg -l corridors.txt corridors.asm`.
