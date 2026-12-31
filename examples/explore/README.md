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

## When there are too many states: LOCK and `--best`

LOCK (`lock.asm`) is a game of timing: a hand runs round a dial, and fire draws a bolt only
while it stands at the right place. When to press is a matter of frames, so nearly every
moment is a state of its own. `--best` doesn't look for all of them. It tries:

```sh
explore examples/explore/best.txt --best --script way.in
c64run examples/explore/lock.prg --input way.in --frames 400 --shot open.png
```

The description has two new kinds of line. `score` says what is good, `keep` which moments
are different enough to keep one of each: here for each number of bolts and tries, and each
quarter of the dial. That is what makes it work: with it the lock opened after 63 to 147
versions (six seeds), in about a second. With dice from the start alone it opened in three of
six runs of 40 seconds, after 558 to 4,525 versions.

- **Read how the versions ended.** The report counts them by reason (each `lose` line, and each side of a `|` in it). If most end alike,
  better inputs or a better start help more than more versions.
- **What the score leaves out gets sacrificed.** Without `10*tries` the first bolts are bought
  with tries that are missing later. `keep` can hold on to moments the score calls worse.
- **Go on in stages.** `--save-state here.state` writes the end of the way, also when the goal
  was not reached; `load here.state` in the next description starts there, with its own goal.
- **Not found is no answer.** Only the complete search can say "can't be reached".

The programs are assembled with `acme -f cbm -o NAME.prg -l NAME.txt NAME.asm`.
