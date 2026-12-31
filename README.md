# r65

**Test C64 programs automatically, without a window.** `c64run` is a headless Commodore 64 for
the command line: it starts your program, moves the joystick by script, waits for the texts you
expect, saves screenshots and says by its exit code whether everything came. A few seconds of
play take about a tenth of a second.

![A small robot collects five stars, played by a script](docs/stars.gif)

```sh
c64run stars.prg --input play.in --until-text "WELL DONE!" --shot won.png
```

```
ok   until "WELL DONE!": frame 125 (cycle 5405402)
picture: won.png
```

The robot above is played by [`examples/c64-test/`](examples/c64-test/): a small game, a
joystick script and a test you can copy.

**Install** (Rust 1.88 or newer; there is nothing else to download but the C64 ROMs, which come
with VICE, see the [quick start](#c64run-quick-start)):

```sh
cargo install --locked --git https://github.com/r47123/r65 --tag v0.4.0
```

**What you can do with it**

- **Play by script:** joystick and keyboard, at a frame or when something happens
  (`@"PRESS FIRE" joy2 fire`).
- **Check:** texts on the screen, single bytes by their label, which voices sound.
- **Look inside:** screenshots, sound as WAV, cycles per routine and frame, every write to an
  address and the instruction that did it.
- **Run the real thing:** PAL and NTSC, disks in a true 1541 (and changing them), cartridges, RAM expansions, SID
  tunes.
- **Search:** can this level be won, and what is the shortest way? [`explore`](#the-explorer-explore)
  runs your game's own code to find out. Too many states to try them all? `explore --best` plays on
  from the best moments and keeps the best way it finds.
- **Ask backwards:** why is this pixel red, and which instruction put that value there?
  [`c64back`](#asking-backwards-c64back) goes back through a run to the cause.
- **Save and go on:** `--save-state` keeps the whole machine, `--load-state` runs on exactly as the
  first run would have.
- **Build on it:** the whole C64 is a [Rust library](#the-library-r65c64).

Timing, picture and sound are modelled on VICE's x64sc and compared with it cycle by cycle, pixel
by pixel and sample by sample. Of the 1,405 C64 tests in VICE's own test bench, 1,275 pass and 94
fail; VICE's published results list the same 94 as failed for x64sc. 34 have no reference picture,
2 were not run.

## For AI coding agents

An agent that writes C64 code can't see the screen. With `c64run` it can run its program, read the
screen as text, look at a picture and get a clear pass or fail. To use it, paste this into your
agent's instructions (`AGENTS.md` or the like):

```markdown
Test every change to the C64 program with `c64run` (it opens no window and asks nothing):

    c64run game.prg --labels game.lbl --input play.in --until-text "GAME OVER" \
           --expect lives=0 --text --shot end.png

- Exit code: 0 all checks passed, 1 a check failed, 2 an error (wrong option, missing file or ROM).
- `--text` prints the screen as text; look at `end.png` for graphics.
- Input script, one line each: `60 joy2 right` (from frame 60), `90 joy2 -` (let go),
  `@"PRESS FIRE" joy2 fire` (when that text appears), `+10 joy2 -` (10 frames later).
  Wait for texts rather than guess frame numbers.
- A wrong value in memory: `--watch lives` shows every write to it and the instruction that did it.
- Too slow: `--profile game.lbl` gives the cycles of each routine per frame.
- The same command gives the same result every time. `c64run --help` explains every option.
```

Labels come from your assembler or compiler: `acme -l game.lbl`, `cl65 -g -Ln game.lbl`, or the
`.lbl` file Oscar64 writes.

## A thousand futures of one moment

![A thousand copies of one running game, each steered differently](docs/kayaks.gif)

In the library, a running C64 is one value you can `clone()`. Here one moment of a small kayak
game is copied 1,000 times, and every copy paddles at random: none reaches the finish. Let the
paddlers look ahead, by trying each move on another copy first, and 60 of 100 do:

![100 random kayaks beside 100 good players on the same river](docs/kayaks.jpg)

The game and the program that made this are in [`examples/wildwasser/`](examples/wildwasser/).

## Where it comes from

r65 began as a Rust port of [py65](https://github.com/mnaberez/py65)'s 6502 core, and that core is
still here for py65 users: the same steps, cycles and memory accesses, about 180 times faster
([details](#the-6502-core)).

It is written with an AI assistant and checked against the originals: VICE, py65 and recorded
behaviour of the real chip. How, and how well, is in the tables below. Found a program that runs
differently? Please open an issue, that is the most useful thing you can send.

## c64run quick start

```sh
cargo build --release --bin c64run        # Rust 1.88 or newer: use rustup (Debian's cargo is too old)
target/release/c64run --help              # every option
target/release/c64run game.prg --cycles 100_000_000 --shot out.png --text
target/release/c64run game.prg --input '60 joy2 fire;300 joy2 up+fire;400 keys space' --until-text 'GAME OVER'
target/release/c64run disk.d64 --seconds 30 --shot out.png   # boots its first file, as VICE does
```

It needs the C64 ROMs (`kernal-901227-03.bin`, `basic-901226-01.bin`,
`chargen-901225-01.bin`), and for a disk the 1541-II's (`dos1541ii-251968-03.bin`). They
are found in a VICE install (Homebrew, `/usr/share/vice`, `/usr/lib/vice`,
`/usr/local/share/vice`, `~/.local/share/vice`: the `C64` and `DRIVES` folders), or in
the folder `R65_C64_ROMS` names (all four files); `R65_DRIVE_ROM` names the 1541 file on
its own. Debian's and Ubuntu's `vice` package comes without the ROMs: take them from the
VICE source archive (`data/C64`, `data/DRIVES`) into `~/.local/share/vice`. The C64 part
in detail: [The C64](#the-c64-c64run); as a library: [`r65::c64`](#the-library-r65c64).

## The 6502 core

A Rust port of [py65](https://github.com/mnaberez/py65)'s NMOS 6502 core
(`py65/devices/mpu6502.py`). It aims to do exactly what py65 does, step by step:
the same registers, the same cycle counts, and the same memory reads and writes
in the same order, so memory-mapped I/O sees what it saw under py65. It runs about
180 times faster. A switch (`Mpu::real_chip`) makes it behave as the chip itself does
where py65 differs, and a small C64 around it (`c64run`) runs C64 programs headless,
cycle for cycle as VICE does.

```rust
use r65::Mpu;
let mut mem = Box::new([0u8; 0x10000]);         // or any type that implements r65::Bus
let mut mpu = Mpu::with_start_pc(&mut *mem, Some(0x0400));
mpu.step(&mut *mem);                             // one instruction
println!("{:04x} {}", mpu.pc, mpu.processor_cycles);
```

`Bus` has `read(addr)` and `write(addr, value)`. Implement it to watch or redirect
memory accesses, like py65's `ObservableMemory`.

## How close to py65

| Check | Result (2026-12-16) |
|---|---|
| `tests/oracle.rs`, single steps: 16,384 random steps from real py65 (registers random, decimal mode included, every 4th with the zero-page pointer at $FF), 64 per opcode, plus 6,144 boundary steps (every opcode at PC $FFFD–$FFFF, $01FD, $0100, $00FE × SP $00/$01/$FE/$FF). Compared: registers, cycles, `excycles`/`addcycles`, every memory access in order | identical |
| `tests/oracle.rs`, ADC/SBC: every A × operand × carry × decimal flag (1 MiB fixture) | identical |
| `tests/oracle.rs`, sequences: 400 runs of 24 mixed events (step, irq, nmi, reset, arbitrary register loads) | identical |
| `tests/generated.rs`: the generator reproduces `dispatch.rs`/`tables.rs` from the vendored py65 (`--check`), and its mutation test (18 cases) passes | ok |
| `tests/klaus.rs`: Klaus Dormann's functional test, including decimal mode | passes |
| Same test on py65 (`tools/py65_klaus.py`) | identical final state: 30,646,177 instructions, 96,240,569 cycles, trap at $3469 |
| Speed on the same test | r65 0.093 s (328 M instructions/s), py65 17.1 s (1.8 M/s) |
| `tests/asm.rs`: assembler, disassembler and address parser against py65's (`tools/py65_asm_oracle.py`): 31,844 cases. 16,896 disassemblies: every opcode with six operand pairs at six addresses without labels and five with ($FFFE and $FFFF among them), text and the order of the bytes read; 8,006 statements (every instruction as py65 writes it, other spellings, mixed case, labels, branch distances at both ends of the reach and one past, radix 10, 2 and 0, broken input, 2,500 random); 6,942 numbers and ranges in 13 radix/width/label settings (radix 0, 1, 2, 8, 10, 16, 36, 37; widths 0, 8, 16, 24, 64). Results and errors compared | identical |

Mutation check: deliberately breaking decimal SBC or ADC's Z flag, the page wrap
of `JMP ($xxFF)` / `(zp),Y`, the `excycles` reset, the reset vector, or the U bit
pushed by `irq` makes `tests/oracle.rs` fail. So the tests can catch a broken
instruction, not only pass. The generator refuses py65 sources whose hand-ported
parts changed (fingerprints), instead of silently generating from them.

## py65 quirks kept on purpose

- **The 105 undocumented opcodes** behave as in py65: the PC skips one more byte, and
  they cost 0 cycles. A real NMOS 6502 executes them (LAX, SAX, DCP, …), and many
  C64 programs use them.
- **`DEC abs` ($CE) costs 3 cycles**, as in py65's table. The real chip takes 6.
- **B flag:** `reset`, `PLP` and `RTI` keep B and the unused bit set in P, as py65
  does; `irq`/`nmi` clear B in P itself.
- **Read-modify-write instructions write once**, as in py65. The chip writes the old
  value first and then the new one, and C64 programs acknowledge the raster interrupt
  with `ASL $D019` through that first write. `Mpu::rmw_double_write = true` gives the
  chip's behaviour for this alone.
- **`JSR` pushes the return address before it reads its operand**, as in py65. The chip
  reads the low byte, pushes, then reads the high byte. That only shows when the `JSR`
  lies in the stack page, where its own push lands.
- **The default start PC is $0000** (`Mpu::new`), as with py65's `MPU()`. Pass
  `None` to `with_start_pc` to use the reset vector.

## Real-chip mode

`Mpu::real_chip = true` (`c64run` turns it on; `--py65` turns it off) gives what an NMOS
6502/6510 does (`src/nmos.rs`): the undocumented opcodes (SLO, RLA, SRE, RRA, SAX, LAX,
DCP, ISC, ANC, ALR, ARR, SBX, the NOPs and the second SBC exactly; the unstable ANE and
LXA with the constant $EE, SHA/SHX/SHY/TAS with the usual high-byte rule; JAM stops the
CPU until reset, reading $FFFF), and the chip's bus: every cycle of every instruction
is one read or one write in the chip's order, dummy reads and the double write of
read-modify-write instructions included. Reset (7 cycles, three stack reads, I set,
A/X/Y kept) and IRQ/NMI entry (7 cycles) run on the bus the same way.

The judge is Tom Harte's single-step test set (MIT; 256 opcodes × 10,000 cases, each
with registers, memory and every bus cycle before and after). `python3 -I tools/harte.py`
downloads it at a pinned commit, checks every file against `tools/harte.sha256` and
writes a compact copy to `~/Library/Caches/r65/` (155 MB; `$R65_HARTE_DIR` moves it).
Each converted file is checked against `tools/harte_bin.sha256` before a run.
`tests/harte.rs` then checks all 2,560,000 cases: registers, flags, memory and the
whole bus trace, every cycle's address, value and direction, identical to the chip's
(for the twelve JAM opcodes the first two cycles, after which the chip hangs).
A second test pins where py65 mode differs from the chip, and that it is nowhere else:
the single write of 24 read-modify-write opcodes, `DEC abs`'s cycles, and one `JSR`
case in 10,000. (py65 mode skips the dummy reads; its reads are checked to be the
chip's in order, with the same values.) Everything else py65 does on the 151 documented opcodes, decimal mode
with invalid digits included, is what the chip does.

**One difference:** py65 raises `IndexError` when an access runs past $FFFF.
r65 wraps around to $0000, as the chip does.

## Assembler and disassembler

py65's one-line assembler, its disassembler and the `AddressParser` both use, ported to
the character, quirks included (see the module docs): `$1F` hex, `+31` decimal, `%11111`
binary, the default radix otherwise, labels and `label+N`; the disassembler writes py65's
text (`LDA $c000,X`, `???` for opcodes py65 does not implement) with labels in place of
addresses. Where they differ: digits are ASCII only (Python's `int()` also reads other
scripts' decimal digits, `１` or `١`), and an error carries py65's value (the text or number
in the exception) but r65's own wording when printed (`syntax error: wat` where Python
prints `wat`).

```rust
use r65::assembler::Assembler;
use r65::disassembler::Disassembler;

let mut asm = Assembler::new();
asm.labels.set_label("chrout", 0xffd2);
assert_eq!(asm.assemble("JSR chrout", 0xc000).unwrap(), [0x20, 0xd2, 0xff]);
assert_eq!(asm.assemble("bne $c000", 0xc010).unwrap(), [0xd0, 0xee]);

let mut dis = Disassembler::new();
dis.labels = asm.labels.clone();
let mem = [0x20, 0xd2, 0xff];
assert_eq!(dis.instruction_at(|a| mem[(a - 0xc000) as usize], 0xc000), (3, "JSR chrout".into()));
```

## Layout

| Path | |
|---|---|
| `src/lib.rs` | CPU state, addressing modes and operations, hand-ported line by line |
| `src/dispatch.rs`, `src/tables.rs` | **generated** from py65's source by `tools/gen_dispatch.py` (the opcode → operation/mode/cycles table), so no cycle count is typed by hand |
| `src/addressing.rs`, `src/assembler.rs`, `src/disassembler.rs` | py65's `AddressParser`, assembler and disassembler |
| `src/nmos.rs` | real-chip mode: the cycle-exact core, one bus access per cycle, undocumented opcodes, reset and interrupt entry |
| `src/c64.rs`, `src/bin/c64run.rs` | a small headless C64 around the core, see below |
| `src/state.rs` | a C64's whole state as bytes: save, load, hash, list the differences |
| `src/screen.rs` | the text on the screen, split screens included, and the patterns to look for in it |
| `src/input.rs` | input scripts (`c64run --input`): frames, and lines that wait for a text, an arrival or a read |
| `src/vicdraw.rs` | the VIC's draw pipeline, cycle by cycle, as VICE's x64sc (`vicii-draw-cycle.c`) |
| `src/explore.rs`, `src/bin/explore.rs` | the explorer: searches a program's states, see below |
| `src/explore/best.rs` | `explore --best`: many versions, the best moments kept |
| `src/back.rs`, `src/bin/c64back.rs` | asks a run backwards: who wrote a byte, where a value came from, what a pixel is made of, see below |
| `examples/c64-test/` | a small game with a joystick script and a test, to copy |
| `examples/wildwasser/` | a kayak game and the program that plays a thousand copies of it |
| `src/profile.rs` | cycles per routine per frame (`c64run --profile`), label files |
| `src/sid.rs` | the SID: registers, envelopes, oscillators, combined waveforms, the data bus ($D41B, $D41C, which voices sound), and `Audio` for `--wav` |
| `src/psid.rs` | `.sid` tunes (PSID/RSID): header, and VICE's PSID driver, started as vsid starts it |
| `src/drive1541.rs` | the 1541 disk drive as VICE's true drive emulation: its CPU and DOS ROM, the IEC bus, the disk turning under the head |
| `src/via.rs` | the 6522 VIA (VICE's viacore: timers, ports, CA/CB lines), used by the drive |
| `src/gcr.rs` | .d64 images as GCR tracks (VICE's layout, skew and error codes), written tracks decoded back; .g64 images; a small .d64 writer for tests |
| `src/p64.rs` | .p64 images (flux pulses), read only; from Benjamin Rosseaux's reference implementation, its notice in the file |
| `src/reu.rs` | the RAM expansion unit and its transfers |
| `src/cart.rs`, `src/eapi.rs` | cartridges from .crt files and memory expansions; the EasyFlash's flash driver by Thomas Giesel, its notice in the file |
| `tests/foundation.rs` | `Mpu::call`, running for a length, the write log, saved states (loaded in the middle of a frame, and with the drive loading and saving), scripts that wait |
| `tests/explore.rs`, `examples/explore/` | the explorer on its demo puzzle, with its mistakes put in on purpose |
| `tests/best.rs` | `explore --best` on both demo programs: the way replayed, the same with any number of threads, on from saved machines |
| `tests/back.rs` | programs with one planted mistake each, whose instruction has to be named; 400 random questions against a complete log; a colourful picture, every 37th pixel explained and compared with what the VIC used |
| `tests/screen.rs` | split screens, bitmaps, patterns, and c64run's options: pokes, address names, dropped frames, the run over time, the input log; `tools/frame-diff.py` |
| `tests/drive.rs` | directory, LOAD, SAVE through the drive, a whole LOAD pinned to VICE's cycles, and disks changed at any moment |
| `tests/commands.rs` | the three programs as they are called: answers on programs of a few bytes, limits, refusals, what is never written over |
| `tests/states.rs` | `c64run --save-state` and `--load-state`: runs in one go against the same runs cut in two |
| `src/sidsound.rs` | the SID's analogue side ported from reSID (VICE 3.10): DACs, filter, mixer, external filter, resampler |
| `src/resid/` | reSID's sampled combined waveforms of real chips (GPL-2+, see its README) |
| `reference/` | py65 vendored unchanged (BSD-3), the generator's and oracle's default source |
| `tools/py65_oracle.py` | writes the three fixtures in `tests/data/` from real py65 |
| `tools/py65_asm_oracle.py` | writes `tests/data/py65_asm.txt`: what py65's assembler, disassembler and address parser make of 31,844 inputs |
| `tools/test_gen_dispatch.py` | mutation test of the generator |
| `tools/py65_klaus.py` | the Klaus test on py65, timed |
| `tools/vice-compare.sh` | a c64run picture against VICE's at the same cycle, in differing pixels; the same input for both |
| `tools/vice-input.py` | runs a program in VICE with the input of an r65 run (`--input-log`), each action before the same instruction; used by `vice-compare.sh` |
| `tools/frame-diff.py` | the first frame at which two `--shots-every` folders part |
| `tools/vic-stress.py` | programs that write VIC registers at pseudo-random cycles, to compare pictures with VICE |
| `tools/vice-trace.sh` | the cycles at which the CPU reaches given addresses, in VICE and in c64run; prints the first difference |
| `tools/vice-diff.py` | the whole machine against VICE after K instructions (clock, registers, all RAM, colour RAM, VIC registers, picture), and a search for the first instruction at which the two part |
| `tools/harte.py`, `tools/harte.sha256`, `tools/harte_bin.sha256` | fetches and converts Tom Harte's 6502 tests (pinned commit, SHA-256 per downloaded and per converted file) |
| `tests/harte.rs` | real-chip mode against those tests; py65 mode's differences pinned |
| `tests/vice_timing.rs`, `tests/data/vice/` | the C64's timing against numbers recorded from VICE, with the probe programs |
| `tools/fetch-testdata.sh` | `klaus`: the Klaus test binary at a pinned commit; `lorenz`: Lorenz's C64 test suite from VICE's repository (pinned revision, both disks). SHA-256 checked; not ours to ship (Klaus's is GPL-3.0, Lorenz's public domain), so they live in `testdata/` (git-ignored) |
| `tests/lorenz.rs` | all 262 programs of Lorenz's suite, on the 8521 and on the 6526 |
| `examples/klaus_bench.rs` | `cargo run --release --example klaus_bench` |
| `python/` | `r65py`, the Python module with py65's `MPU` interface (its own crate, the only one with a dependency), see below |

```sh
./tools/fetch-testdata.sh        # once (network; needs c1541 from VICE); without it the Klaus and Lorenz tests are skipped
python3 -I tools/harte.py        # once (network, 1 GB down, 155 MB kept); without it tests/harte.rs is skipped
cargo test --release
# after a py65 update: copy it into reference/, then
python3 -I tools/gen_dispatch.py --check    # refuses if hand-ported parts changed
python3 -I tools/gen_dispatch.py            # regenerate dispatch.rs / tables.rs
python3 -I tools/py65_oracle.py             # rewrite the fixtures
python3 -I tools/py65_asm_oracle.py         # and the assembler's
```

Reference: py65 commit f857233 (2026-10-29).

## Python (`r65py`)

A py65 script switches with one line:

```python
from py65.devices.mpu6502 import MPU   # before
from r65py import MPU                  # after
```

```sh
python/build.sh                    # cargo build --release --locked; prints the PYTHONPATH
PYTHONPATH=…/r65/python/target/py python3 script.py
python3 -I python/test_vs_py65.py  # against the vendored py65
```

Nothing is installed: the module is imported from `python/target/py`, built `--locked`
against pyo3 0.30.1. It is its own crate, so `r65` itself still has no dependencies.

Same registers, cycles and memory accesses as py65, in the same order. `memory` may be an
object with `__getitem__`/`__setitem__`, called for every access as py65 calls it (a
`bytearray` subclass included), or a plain 64 KiB `bytearray`, which is read directly.
py65's own assembler and disassembler work with it; of py65's other members, the
interface a script and an I/O class use is there (registers, cycle counters, `step`,
`reset`, `irq`, `nmi`, `ByteAt`, `WordAt`, the constants and tables), the opcode methods
and stack helpers are not. Differences: `MPU()` makes a `bytearray` rather than a list;
registers are masked when set, and a memory value outside 0-255 raises ValueError. While
an instruction runs, the memory object sees the registers as they were before it
(`processorCycles` is then what py65 shows; `pc` and the others lack what the instruction
has changed so far), and setting a register or stepping again from there raises
RuntimeError. An exception from the memory object stops the instruction at that access,
as in py65 (what it changed before stays: a failing `LDA $D012` leaves PC past the opcode
and counts no cycles), and comes out of `step()`. Additions: `run(n, until=addresses)`
steps inside Rust (stopping at a JAM; Ctrl-C gets through), and `real_chip` /
`rmw_double_write` / `jammed`.

| Check | Result |
|---|---|
| `python/test_vs_py65.py`: 60 runs of 3,000 random events (step, irq, nmi, reset, register loads) on random memory | identical registers, cycles and ordered access log after every event |
| the same, deliberately broken (`rmw_double_write` / `real_chip` on one side) | caught |
| memory objects that read the cycle counter, step again or set registers from inside an access; a `bytearray` subclass; py65's assembler and disassembler on it; a subclass with its own `__init__`; memory that refers back to its MPU (collected); `WordAt` at 2^63-1; a value of $1EA; `run()` with a set, a generator, a JAM and a signal | as py65, or refused with a Python exception where noted above |
| a memory object that raises, on a load, a store, a read-modify-write, a JSR's next opcode and an indirect load | stops at the same access as py65: same registers, cycle counters and access log |
| real py65 scripts, import line changed | every line printed and every file written byte-identical |
| speed, a tight loop, list/bytearray memory | py65 2.8 M instructions/s; `step()` from Python 29 M/s; `run()` 230 M/s |
| speed, scripts whose own Python memory class is called for every access | 1.4 to 1.8 times faster: the Python memory class is most of the time |

So such scripts gain little: their time goes into their own Python I/O class. To make
them fast, their I/O would have to move into Rust, which is what `c64run` is.

## The C64 (`c64run`)

`r65::c64` puts the core into a C64: RAM, banking via $00/$01, the real ROMs
(found in a VICE install or `$R65_C64_ROMS`, see the quick start), both CIAs (timers,
interrupts, timer output on PB6/PB7, keyboard in both directions, joysticks; the
8521 of the C64C as in VICE's default machine, or with `--old-cia` the 6526), the VIC raster with raster
interrupts, SID registers, and the VIC as VICE's x64sc draws it, cycle for cycle
(`src/vicdraw.rs`, the 8565 of the C64C). Each g-access is made in its own cycle with
the registers and bank of that cycle, sprite pointers and data in theirs, and every
register write is kept with its cycle; the draw pipeline replays a line cycle by cycle
(border flip-flops, grey dot, late badlines with their shifted characters, sprite
crunch). So a colour, scroll, mode, $D018 or bank change in the middle of a line shows
where VICE shows it. The C64C's glue chip shows bank 3 to the VIC for one cycle between
banks 1 and 2. Pictures are in the colours VICE 3.10 writes into its screenshots.
Sprite collisions ($D01E/$D01F, their interrupts) are found by drawing each line as it
ends, from the program's first read of those registers or its first enabling of a
collision interrupt on (the last frame's lines are drawn at that moment); that costs
5 to 15 % (only lines with sprites are drawn, without colours: `Draw::collide`).
`--collisions` starts it at power-on. A read in the middle of a line sees the collisions of the pixels drawn
up to its cycle, as in VICE (the line so far is replayed), and a read clears its register
one cycle later, losing that cycle's collisions as VICE does (`tests/data/vice/collide.asm`).
The collision interrupt comes in the cycle of the pixel. Collisions from before the first look are only
those of the last frame, and a program that only polls $D019 for the collision bits
(no collision interrupt on, no read of $D01E/$D01F) needs `--collisions`.
Random programs that write VIC registers at every cycle of the line
(`tools/vic-stress.py`: colours, scrolls, modes, $D018, sprites, $D015, $D017, the bank;
280 moments) and several games match VICE's screenshots pixel for pixel.

Time is kept per cycle where a program can see it. All of this was measured in VICE
3.10 (x64sc) and is pinned in `tests/vice_timing.rs`:

- Reset takes 6 cycles; from power-on to READY and to a program's first instruction
  every interrupt comes at VICE's cycle.
- The VIC stops the CPU (BA) for a badline's character fetches (cycles 11-53 counted
  from 0) and around each sprite's data fetch; a sprite switched on in the chip's
  cycle 56 (its second DMA check) is fetched too, its first byte taken off the bus
  because BA was low too briefly. Write cycles still go through; the CPU
  stops at its next read. A register read that is delayed reads late (a `CMP $D012`
  held over the end of a line sees the new line).
- A write to $D011 can make a line a badline in the middle, or take a badline back
  before its fetches begin. After a late start the first three characters read $FF, in
  the colour of the CPU's next opcode, as on the chip.
- The CIAs follow Wolfgang Lorenz's model of the chip's delay stages: a timer started
  with a load reads its latch for three cycles (two without), never reads 0 (the
  period is latch + 1), counts once more after a stop; one-shot, timer B counting A's
  underflows, PB6/PB7 pulse and toggle. The 8521's interrupt line falls in the cycle
  after the underflow, the 6526's one later; ICR bit 7 shows from that cycle. Reading
  the ICR releases the line, but the CPU has already seen it low in the cycle before;
  an 8521 read in the underflow cycle itself delays the line by one. Enabling a
  source in the mask that has already fired pulls the line.
- A raster interrupt comes in its line's first cycle (line 0: the second; in line 0's
  first cycle $D011/$D012 still read 311). The compare is an edge, as in VICE: it fires
  when raster and compare start to match, not while they keep matching. A compare moved
  away and back within a line fires again; one set to the next line in the last cycle
  of a matching line fires nothing (`tests/data/vice/rasteredge.asm`).
- NMIs (CIA 2, RESTORE is not wired) are edges, taken at the first decision after
  the fall and before an IRQ. Nothing is taken right after BRK; an NMI that falls
  before the flags are pushed takes over a BRK or IRQ entry (NMI vector, the pushed
  data stays).
- The CPU port's unused bits keep the last level driven onto them; bits 6 and 7 lose it
  after 350,000 cycles plus up to a fifth more at random, as in VICE. Bits nothing drives
  (colour RAM's upper nibble, $DE00-$DFFF without a cartridge) read what the VIC fetched
  in the first half of that cycle. Colour RAM powers up with VICE's table (not zeros),
  which shows in the 24 cells the KERNAL never clears ($DBE8-$DBFF). RAM powers up with
  VICE's pattern (`00 00 FF FF FF FF 00 00`, inverted every 16 KB, about one bit in a
  thousand flipped at random).
- VICE draws random numbers for the flipped RAM bits, the TOD jitter and the port bits'
  leak times, seeded from the time of day unless it runs with `-seed N`. r65 draws the
  same numbers in the same order (`src/vicerand.rs`, VICE's PCG generator): `c64run
  --seed N` (default 1) powers up with exactly the RAM of `x64sc -default -warp -seed N`
  (some option between `-default` and `-seed`: right after `-default`, or before it, VICE
  powers up with another RAM, for reasons of its own; pinned in tests/vice_timing.rs), and the
  sprite pointers and idle bytes the VIC fetches from it match too
  (tests/vice_timing.rs).
- Without a drive on the serial bus, $DD00's CLK IN and DATA IN read the C64's own CLK
  OUT and DATA OUT (inverted), as VICE does with drive 8 off; `--disk` puts a 1541 on it
  (VICE's default machine has one).
- The CPU decides in an instruction's last cycle whether an interrupt comes next, from
  the line as it was one cycle earlier; a taken branch decides a cycle sooner; `CLI`,
  `SEI` and `PLP` take effect one instruction late.
- Every CPU access is one cycle: the VIC, the CIAs and the interrupt lines see each
  read and write in the cycle the chip makes it (with `--py65`, whose core has no bus
  cycles, an instruction's cycles pass after it).

`c64run` starts the program when VICE does (`x64sc -autostartprgmode 1
+autostart-delay-random`: RUN is typed one instruction after 3 s have passed; VICE's
default adds a random delay), and a picture shows the screen as it is at that cycle,
as VICE's screenshot does. `tools/vice-compare.sh GAME.prg CYCLES` counts the pixels
in which the two differ, with `--input SCRIPT` and `--poke` for both (joysticks, keys, typed
text and pokes reach VICE before the same instruction as in r65; `--disk` gives each its own
copy); `tools/vice-trace.sh GAME.prg CYCLES ADDR…` compares the
cycles at which the CPU reaches the given addresses (`c64run --trace ADDR` prints
them; with `--regs` also A, X, Y, SP and P). `8:ADDR` is an address in the drive's CPU
(with a .d64 to boot or `--disk DISK.d64`; VICE works on copies, as it writes SAVEs into
the image): `tools/vice-trace.sh --regs --disk blank.d64 saveload.prg 18000000 0846 0858
8:e853 8:fe67` is the comparison behind `tests/data/vice/drive_saveload_trace.txt`
(`--keep DIR` keeps both traces). Both run VICE with `-console`, so no window
opens. `--debugcart` ends the run at the first write to $D7FF, as VICE's `-debugcart`
does (Lorenz's tests and VICE's own test programs report that way); c64run prints the
value and exits with 0 for 0, 1 for any other (VICE exits with the value itself). A JAM
stops the CPU, not the machine: c64run reports it as a failure (address, frame, cycle)
and runs on to the end of the budget, as VICE does with `-console` (no JAM dialog), so
the picture at the end is VICE's.

```sh
cargo run --release --bin c64run -- program.prg --cycles 100_000_000 --shot out.png --text
```

Worth knowing when using it (`c64run --help` has the rest):

- **Two clocks.** `--cycles` and `--frames` count from power-on, as VICE's
  `-limitcycles` does; `--input`, `--until-text`, `--shots-every` (and the shots' file
  names, `DIR/f000150.png`), `--profile-from` and the report count frames from the program
  start, about 150 frames later. `--frames-after-start N` and `--seconds S` count from
  the program start too. A run takes one of the four.
- **The start.** A .prg starts when VICE starts it (3 s after power-on); `--quick-start`
  starts it as soon as BASIC is READY, about 0.8 s earlier, so frames and cycles no longer
  line up with VICE's. A .d64 boots its first file (`--file NAME` another).
- **Milestones.** A run stops at the start of the frame in which the last `--until-text`
  was seen, so the picture at the end can be half drawn. The screen's text is read in the
  character set the VIC shows (`--text`; the KERNAL's upper-case set gives `READY.`) and in
  the lower-case set (`ready.`, as `C64::screen_text` reads it); a milestone counts in
  either. `"GAME OVER & SCORE"` are two texts in the same frame, `{$51}` is a screen code,
  and an umlaut stands for any character the program has drawn itself.
- **Input.** Joystick directions join with `+` or `,` (`joy2 up+fire`); in a file, one
  entry per line and `#` comments; inline, `;` separates them.
- **Input that waits.** A line can begin with what it waits for instead of a frame:
  `@"PRESS FIRE" joy2 fire` (that is on the screen), `@main_loop:3 joy2 left` (the CPU
  comes to a label or address for the third time), `@read:$dc00:50 joy2 right` (just before
  the 50th read of a chip register). `+5 joy2 -` comes 5 frames after the line above
  (in the same `--input`), also when that one waited. The `@` lines wait for each other in their order. The report gives
  the frame and cycle of each, and names one that never came. Several `--input` add up to
  one script, of 16 MB at most.
- **`--watch ADDR[:COUNT]`** (or a label) lists every write to these addresses: old and new
  value, clock, frame, raster line, cycle and the instruction's address. Writes to a chip
  are marked `(io)`, those to the RAM under it are not.
- **`--peek`** shows memory as the CPU sees it ($01 decides what is at $D000-$DFFF);
  `--peek 'io:$d020'` reads the chip (quoted: `$` means something to the shell), `--peek 'ram:$a000:16'` the RAM under the BASIC ROM.
  Numbers are decimal unless written `$hex` or `0xhex` (`--peek 30` is address 30).
- **`--trace ADDR`** gives the clock, raster line and cycle of the instruction's start
  (before a badline holds up its opcode fetch), and A, X, Y, SP and P before it, as
  VICE's `trace exec`. The `cpu:` line at the
  end shows the registers in hex, the flags as VICE's monitor does (`NV-BDIZC`).
- **`--disasm ADDR[:N]`** (or a label) disassembles N instructions at the end, with the
  labels of `--labels FILE` (or `--profile`'s) on addresses and operands; undocumented
  opcodes under VICE's monitor names.
- **Collisions** cost 5 to 15 % of the speed, from the program's first look at them on.
- **Addresses** are written the same way in every option and in scripts: a label (`--labels
  FILE`), `$c403`, `0xc403`, `c403`, `0810`, or decimal `50179`. Bare digits are decimal
  unless there are four of them with a letter or a leading 0.
- **`--poke ADDR=VAL[,VAL]`** writes bytes just before the program's first instruction; `poke`
  in a script does it later (`@game_start poke lives=9`).
- **Split screens.** The text is read as the VIC drew it, each row from its own screen
  address. In bitmap mode the report says that there is no text.
- **The run over time.** `--text-every N`, `--peek-every N ADDR`, `--shots-every N DIR`, each
  also as `N:FROM-TO`. `tools/frame-diff.py A B` names the first frame at which two folders
  of pictures part, and where in the picture.
- **`--dropped ADDR[:N]`** counts the frames a program misses. ADDR is the instruction right
  after its wait for the frame (N: it should come by every N frames).
- **`type` and the program.** `type` fills the keyboard buffer whether the program reads it
  or not, so a program that empties the buffer first loses the keys: wait for the prompt,
  `@"NAME?" type ADA\r`.
- **Bots** (programs that look at the game and press keys): stop at a label the main loop
  passes once per frame (`C64::run_to_next`), not at a clock value or after a frame's cycles,
  or half of the variables are this turn's and half the last one's.
- **Other machines.** The default is a PAL C64C. `--old-vic` gives it the 6569 of the older
  boards (`--old-cia` their CIAs, `--sid 6581` their SID); `--ntsc` makes it an American one
  (65 cycles, 263 lines, 60 Hz; the 8562, with `--old-vic` the 6567R8), `--ntsc-old` one of the first
  (64 cycles, 262 lines; the 6567R56A). NTSC pictures are 384x247, as VICE's.
- **The expansion port.** `--reu KB` is a RAM expansion unit of 128 KB to 16 MB, `--cart
  FILE.crt` a cartridge (plain 8K, 16K and ultimax, Action Replay, Atomic Power, Retro and
  Nordic Replay, EasyFlash, Super Games, Pagefox; no freeze buttons, and what an EasyFlash writes is
  not saved), `--expansion NAME` one of `georam`, `dqbb`, `ramcart`, `isepic` and
  `plus60k`.
- **`--seed N`** changes what VICE's random numbers change: some flipped bits in the power-on
  RAM, the jitter of the time-of-day clocks, the leak times of the port bits. It does not
  change what a game makes of `$D41B`, `$D012`, the timers or the KERNAL's RND when the input
  is the same: for another course of the game change the input's timing, or poke its seed.

### Comparing with VICE

`tools/vice-diff.py PROGRAM --at K` stops VICE after K instructions and runs c64run to
the clock VICE stopped at, then compares the instruction count, the clock, the
registers, all 64 KB of RAM, the colour RAM, the VIC's registers and the picture. VICE's
instruction count and c64run's start at the same instruction, so K means the same in
both; c64run cannot stop before the program has started. `--find` looks for
the first instruction at which the two part: it probes evenly spaced points (`--scan`,
default 8), then bisects below the first that differs, and prints the last instruction
that agrees and the first that does not, with what differs. Two machines can part and
come together again (a poll loop one pass late, realigned by the next badline), so a
difference that heals between two scan points is missed; more points or a narrower
`--from`/`--cycles` find it. Each probe is a few seconds; a search over 20 s of C64
time takes one or two minutes. Over the first 30 M cycles of a game the two
machines are the same at every probe; on a program that polls the TOD clock (seed 1)
the search ends at an `LDA $DC08` at clock 3,054,367 that reads $01 in VICE and $00 in c64run,
the tie described below.

What makes VICE and c64run differ when nothing is wrong, and how the tools avoid it:

- **Windows.** Every VICE run here uses `-console`: no window opens, and traces,
  `-exitscreenshot` and the monitor work the same.
- **Random numbers.** VICE seeds its generator from the time of day: flipped bits in the
  power-on RAM, the TOD jitter, the port bits' leak times and the SID filter's noise
  differ between two VICE runs. Run VICE with `-seed N` and c64run with `--seed N`
  (default 1); `tools/vice-diff.py --seed N` passes both (the wav of `sidsound.prg` is
  VICE's sample for sample with seeds 1 and 2). Never put `-seed` right after
  `-default`: that gives another power-on RAM (`-default -warp -seed 1` is r65's). Not
  drawn: VICE (with mouse support) draws numbers when a program reads the paddles
  ($D419/$D41A, here always $FF), so a program that reads them shifts VICE's later
  draws.
- **The start.** VICE's default autostart adds a random delay:
  `-autostartprgmode 1 +autostart-delay-random` is the start c64run copies.
- **The drive.** VICE's default machine has a 1541 on the serial bus, which pulls its
  lines; c64run has one only with `--disk`. Without a drive $DD00 reads differently
  from the KERNAL's boot on: use VICE's `-drive8type 0`, or give both machines the disk
  (`vice-diff.py --disk`).
- **The SID.** VICE runs its SID only with a sound device that does something: with
  `-sounddev dummy` (what `vice-compare.sh` and `vice-trace.sh` use) $D41C stays 0.
  `vice-diff.py` uses `-sound -sounddev wav -soundarg /dev/null -soundwarpmode 1`.
- **Ticks in a stall.** VICE handles its alarms (the TOD ticks among them) after each CPU
  cycle, but not inside a badline or sprite stall: a tick due there is handled when the
  CPU reads again, and the next one counts from then. r65 does the same.
- **Ties.** Where two alarms are due in the same cycle, VICE takes them in the order of
  its alarm table, which every alarm set or removed reorders. r65 does not keep that
  order; it matters for the TOD clocks (see below), whose two CIAs tick in the same cycle
  at least once a second.
- **The drive's clock.** VICE runs the drive's CPU in catch-ups, so the clock a drive
  trace shows is coarse: align drive traces by PC and registers.
- **The monitor's bank.** `bsave` saves from the bank set before the run; a `bank` command
  inside a checkpoint's command does not take effect. `vice-diff.py` therefore runs VICE
  twice side by side, one for RAM and one for the I/O bank.

Game tests: `--input SCRIPT` presses joystick directions, fire and keys by frame
(`60 joy2 fire;64 joy2 -;300 keys space,w`; frames count from the program start;
`type` queues text of any length through the keyboard buffer (nothing goes in before
cycle 985,248, VICE's wait for the KERNAL), `type "PRINT#15,A;B"`
keeps `;` and `#`, `{$a0}` types any PETSCII code), `--until-text` stops at a text on
the screen (several form a sequence of milestones, each reported with its frame; each
must appear after the one before it was found; two texts drawn on the same screen are one
milestone, `A & B`), `--expect-text`,
`--expect ADDR=VAL` and `--peek ADDR[:N]` check the end state. The exit code is 1 when
a check fails or the program does not start (a LOAD from disk that fails: the machine
runs on, and picture, text and RAM show why), and the screen is printed. A small shell script around this can build a
set of games and check their milestones after every change, a game played from title
to game over by an input script in a second or two.

Cycle budget: `--profile LABELS` prints how many cycles each routine took per frame,
on average and at most (with the frame of the maximum), its own ("self") and with what
it called ("incl"), VIC stalls included. Labels come from acme (`acme -l FILE` or
`--vicelabels FILE`), Oscar64 (the `.lbl` it writes) or cc65 (`cl65 -g -Ln FILE`); `-`
runs without. A routine
is what a `JSR`, an interrupt or a `JMP` to a label enters; an interrupt handler's time
is its own, not the interrupted routine's. A label a compiler made up (cc65's `L0193`,
`__HEADER_LAST__`) names an address only when it has no other, and a `JMP` to one is a
loop, not a call. `--profile-from FRAME` skips a title screen.

```
$ c64run build/test.prg --cycles 30_000_000 --profile labels.txt --profile-from 100
routine                        calls/f self avg     max incl avg     max   frame % incl
main                              0.00       73     214    18018   19344     103  91.7%
wait_frame                        1.00    12472   19333    12472   19333     103  63.4%
draw                              0.16     1475    9416     2156   13966     583  11.0%
irq                               1.00     1438    8239     1438    8239     356   7.3%
```

(Here 63% of every frame is spent waiting for the next one; the worst frame for
drawing is 583.) Profiling costs about a quarter of the speed.

Sound: the SID's envelope generators and oscillators run (`src/sid.rs`, reSID 1.0's
behaviour cycle by cycle, jumping between events), as the 8580 of the C64C (VICE's
default) or with `--sid 6581` the older chip: $D41B (voice 3's waveform, the noise that
games use for random numbers) and $D41C (its envelope) read as in VICE, read for read, and
so does a write-only register (the data bus's last value, until it fades). Two or three
waveforms at once come from reSID's tables sampled from real chips, so $D41B reads as in
VICE for those too (`sidcomb`, 7,680 reads per chip). It is also known which voices sound (envelope above zero, a waveform, a
frequency, volume up). Every run reports in how many of its last 50 frames each voice
sounded; `--expect-sound 1,2,3` fails a run in which a listed voice was silent all that
time (`--sound-window FRAMES` changes the 50), so a game test can check that the music
still plays at its last milestone. `--sid-log FILE` writes every
SID register write with its clock, frame, raster line and cycle.

`--wav FILE` writes what the SID plays (16-bit mono, 44.1 kHz), rendered by r65 itself
(`r65::sid::Audio`, `src/sidsound.rs`): reSID's analogue side as VICE 3.10 runs it, ported
line by line — the waveform and envelope DACs, the filter (the 6581's VCR model, the
8580's), its noise, the mixer and volume, the external filter and the FIR resampler. The
result is VICE's wav sample for sample, on both chips: a game's title tune (225,760 samples), 30 s
of a game's music with a resonant low-pass sweep, and the probe
`tests/data/vice/sidsound.asm` (filter modes, sweeps, digis via $D418, ring modulation,
sync, noise; pinned in `tests/vice_timing.rs`). Two things make that comparable: VICE's
sound SID starts at cycle 63 after power-on (`sid::VICE_SOUND_START`), and its filter
noise comes from `rand()` seeded with the time, so VICE has to run with `-seed 1` (r65
reproduces that sequence as macOS's C library draws it, where all of this was measured;
VICE built on another system draws other noise); without it two VICE runs differ by
about 1.5 in rms. VICE's
wav begins after its autostart, at r65's sample 132,295 (`sid::VICE_WAV_FIRST`), and
`c64run --wav` starts its file there: the two files are the same, sample for sample
(checked on the probe and on 30 s of a game's music, both chips). c64run's runs to the end
of the budget; VICE writes whole sound fragments (32 samples by default on macOS, 128
elsewhere) and leaves out the last, unfinished one, so its file is up to a fragment
shorter. For a .d64 the wav starts at the program start (VICE's start is not pinned
there). A run with
`--wav` takes 17x real time instead of 93x, plus 0.2 s (6581) or 0.5 s (8580) to build
the tables. `--seconds S` runs S seconds from the program start, `--mute 1,3` takes
voices out of the mix (VICE's voice mask), `--mute d` keeps the sound's volume at 15
whatever $D418 says (the volume-register digis go quiet; muting all three voices does not
always: on the 6581 a $D418 that switches the filter outputs on still carries their DC
offset, as in reSID, so `--mute d` is the way). That is enough to check songs on both
chips without listening: dropped notes (the ADSR delay bug), silent voices, clipping,
digis much quieter on the 8580, stretches far louder on one chip.

Music without VICE: `c64run TUNE.sid --seconds 60 --wav out.wav [--song N]` plays a
`.sid` file (any single-SID PSID/RSID tune in machine code: no MUS, no
BASIC RSID) with VICE's PSID driver, set up as
vsid does it (`src/psid.rs`: the driver at power-on behind a CBM80 signature, INIT with
the song, PLAY from the raster or CIA 1 interrupt per the header's speed bits, the header's
SID model unless `--sid`). vsid runs VICE's older x64 CPU core, not x64sc's, so its wav
matches r65's through the driver's setup (the volume write lands on the same sample) and
then differs by 1-3% rms (two test tunes; no drift): writes land a few
cycles apart. The same tune built as a PRG is exact to x64sc. Speed: 16x
real time, about the same as sidplayfp (14x), which uses a different SID model
(reSIDfp).

VICE runs its SID only with a sound device that does something: with `-sounddev dummy`
(what the tools here use) $D41C stays 0, and with reSID's "fast" sampling too. The two
probes in `tests/data/vice/sidenv*.asm` were recorded with `-sound -sounddev wav`.

What is pinned, and by what:

- **VICE recordings** (`tests/vice_timing.rs`, `tests/data/vice/`): the timing rules
  above, each as the cycles (and with `--regs` the registers) at which VICE's CPU
  reached given addresses in a probe program; and `tests/drive.rs`: the 1541's LOAD and
  SAVE, every drive interrupt against VICE's monitor. These are the only checks that
  compare with VICE inside the test suite.
- **Lorenz's suite** (`tests/lorenz.rs`): the CPU and both CIA chips, judged by the
  programs themselves.
- **VICE's own test bench** (`testbench` in VICE's repository, r46550; run by hand on
  2026-12-25, its programs are not part of this repository): of the 1,405 tests for
  the C64, 1,275 pass and 94 fail, and the results VICE publishes for its own x64sc (r45942)
  list all of these 94 as failed on the same chip. For 34 the bench has no reference picture. Two were
  not run: one needs a 1581 drive, one a PLUS256K, on which x64sc itself times out. The NTSC programs were
  also compared with x64sc 3.10 picture by picture: 120 of 121 are the same, the other shows the random
  jitter of the time-of-day clock.
- **Unit tests** in `src/c64.rs`: the pieces one by one (BA, badlines, CIA delay
  stages, NMI edges, edge-case probes). They pin what the code does;
  where no VICE recording covers a case (a sprite turned off in cycle 55), they are
  the code's word, not VICE's.
- **Picture probes** (`tests/vice_timing.rs`): programs from `tools/vic-stress.py`, a
  bank-switch and a late-sprite probe, their pictures pinned after comparing them with
  VICE's screenshots pixel for pixel.
- **Games**, outside the test suite, compared by hand with `tools/vice-trace.sh` and
  `tools/vice-compare.sh`: six games in assembler and in C reach
  their interrupt handlers and main loops at the same cycle as in VICE, with the same
  A, X and Y, at every trace point compared (from 2,956 to 71,983 per game, over 25-60 M
  cycles), and their pictures at the moments compared were identical, but for one pixel
  in one game at the time: the grey dot the 8565 VIC draws where a colour register
  changes mid-line, which r65 has drawn since. That is evidence for those runs, not a
  proof for every program.

Lorenz's C64 test suite (2.15, VICE's copy): all 262 programs pass on the 8521 (the
`new` disk) and on the 6526 (the old disk), 524 runs in about 18 s. VICE 3.10 itself
fails the old-CIA `irq` test on its default 8521, which is how the default was
settled.
100 M cycles take about 1 s, 99 times real time (VICE warp: 9.8 s).

A 1541 (`--disk DISK.d64`, or a .d64 instead of a program, which is booted as `x64sc
-autostart DISK.d64` boots it: LOAD"*",8,1 typed at VICE's moment, RUN when READY. is back,
both on VICE's cycle; `--file NAME` loads that file instead of the first): the drive's own CPU runs its DOS ROM (the 1541-II's from the VICE
install, VICE 3.10's default drive), with VICE's two VIAs, IEC bus, disk rotation (speed
wobble included), GCR layout and catch-up schedule. Loading 36 blocks with the KERNAL is
VICE's LOAD cycle for cycle: every drive instruction and every C64 instruction on the same
C64 cycle, compared once against VICE's monitor; `tests/drive.rs` pins the C64's milestones
and every drive interrupt (1,379 hits, each with its C64 cycle and the drive's registers,
`tests/data/vice/drive_load_trace.txt`). An 83-block LOAD was compared too: every drive instruction
over its first 3.9 M cycles, the serial routines of both sides over the first 12 M, and
points across all 57 M. A LOAD takes about 25 s of C64 time, run in under half a second.
SAVE works, as VICE: the first write switches the drive for good to VICE's simulation of
the read/write circuit at 16 MHz (`rotation_1541_gcr`: flux filter, counters, shifter, SO
delay, its fixed-seed random flux reversals), so a SAVE and everything after it on that
disk is VICE's cycle for cycle too (tests/drive.rs: SAVE then LOAD back, every drive
interrupt pinned as for the LOAD). That model costs
about half the speed. `--disk-out` keeps the result, written back as VICE writes a .d64:
each written track decoded sector by sector, its error bytes set where a sector does not
decode (and cleared where it is written good again).

`--disk` also takes a .g64 (the tracks as GCR bytes) and a .p64 (every flux pulse with its
place and strength), as copy-protected disks need them. Both turn under the 16 MHz
simulation from the start, as in VICE; like VICE, r65 takes a .g64 track's density from its length and
not from the file's speed zones. What is written goes back into a .g64; .p64 images are
only read (`--disk-out` refuses one that is in the drive at the end, `--disks-out` any). Writes to a track the image has no room for are not
kept, as in VICE; `--disk-out` says which.

A `disk FILE` line in an `--input` script changes the disk while the program runs, for games
on several disks or with a save disk; `disk -` takes it out:

```
@"INSERT SIDE 2" disk side2.d64
+100 keys space
+5 keys -
```

The change takes as long as in VICE: the drive's light barrier sees the old disk leave and
the new one come, and only after 1.8 s (about 90 frames) can the new one be read. A program
that loads sooner gets the error it gets in VICE. What was written on a disk is on it when it
comes back later in the run; the files themselves are not written to. `--disks-out DIR`
writes every disk of the run, as it is at the end, under its file's name into DIR.

Nothing is written over what the run reads: a result (`--shot`, `--save-state`, `--disks-out` …)
that would go into one of its files, also by a link, or into the same file as another result,
is refused before the run, or at the latest as it is written (then with exit code 2; what was
written before stays). A picture of `--shots-every` doesn't go through a link. Two may be named on purpose: the only disk of a run with
`--disk-out`, and the loaded state with `--save-state`. A saved state holds its disks' names
exactly as they were written: a path with folders is in it with them, so to pass a state on,
name the disk without its folder. After `--load-state` no result goes over a file
that has such a disk's name and is there already; for a second run into the same folder,
take the first one's files away or name another folder.

Compared with VICE 3.10 (`attach` and `detach` in its monitor) for eleven changes, early and
late, after a LOAD and after a SAVE, and three with .g64 images: the clock of every interrupt
in the drive is the same (`tests/drive.rs` pins the ends of the eleven). `tools/vice-input.py`
cannot repeat a run with `disk` lines (VICE's binary monitor has no command for it) and says so.

**Going on from a saved state.** `--save-state FILE` writes the whole machine at the end of a
run, `--load-state FILE` in place of a program goes on from there. A long way into a game is
run once, and many versions of what comes next start from it:

```sh
c64run game.prg --input way_in.txt --frames-after-start 9000 --save-state level5.state
c64run --load-state level5.state --input '10 joy2 fire;40 joy2 left' --frames-after-start 300 --shot a.png
c64run --load-state level5.state --input '10 joy2 right' --frames-after-start 300 --shot b.png
```

- **Frames count from the load**, for everything that otherwise counts from the program start
  (`--input`, `--until-text`, `--shots-every`, `--seconds`, `--frames-after-start` …). `--cycles`
  and `--frames` still count from power-on. To compare a run in two parts with one in one go,
  use `--cycles`: a limit is passed by the last instruction (or a long transfer of the RAM
  expansion), and the frames of the second part count from there.
- **The machine is what it was:** model, cartridge, RAM expansion, seed, the drive in the
  middle of what it does, all disks of the run with what was written on them. Options that say
  what the machine is are refused with a load. `disk` lines go on working; a disk
  the state knows is taken as it was left, not from its file.
- An input script's place is not in the state; held keys and joysticks are.
- A run cut in two is the same run: `tests/states.rs` compares the saved bytes, the picture, the
  RAM and the sound (`--wav` in both parts gives the two pieces of the one recording, with the
  first part's `--mute`) on
  four machines, with a cartridge, and with a disk being written, changed and read.
- A state fits the r65 version and the ROMs it was made with; others are refused with a
  sentence, and so are files over 256 MB. It holds the program's memory and the disks: don't pass on what you may not pass on.

The CIAs' time-of-day clocks are VICE's: a mains tick every 1/50 s on VICE's schedule
(including its habit of handling a tick that falls into a badline stall only when the
CPU reads again), the 5/6-tick divider of CRA bit 7, BCD with AM/PM, the latch on
reading the hours, stop/start on writing hours/tenths, the alarm and its interrupt.
VICE jitters each tick by 0-3 cycles from its random numbers, which r65 draws as VICE
does. Where CIA 1 and CIA 2 tick in the same cycle (at least once a second, when both
resynchronise to the full second) VICE takes them in the order of its alarm table, which
depends on every alarm VICE has set and removed; r65 takes CIA 1 first. From the first
such tie on, the two can draw different numbers: a program that polls the clock sees a
tenth within one poll loop of `x64sc -seed N`, not always in the same cycle
(tests/vice_timing.rs).

Not modelled: the first C64's discrete glue logic, VICE's order of CIA 1 and CIA 2 TOD ticks that fall into the same cycle (see
above), the CIAs' serial port as an input (it sends, with its interrupt), CNT and FLAG, the drive VIAs' shift register (no bit moves, no interrupt
comes) and their CA2/CB1/CB2 as inputs, freeze buttons, the SID's sound in reSID's other
sampling modes (only VICE's default, resampling, is ported), tape, and a disk drive
unless one is asked for (`--disk`; without it a program's KERNAL LOAD of a second file
fails). A raster compare written for the current line triggers from the cycle after
the write, as in VICE, so a write in the line's last cycle triggers nothing (except on
line 311), and an acknowledge in $D019 counts up to the line's last cycle: both swept
cycle by cycle against VICE (`tests/data/vice/rastercmp*.asm`). VICE stays the judge for looks and
sound. What is done and what is open: `STATUS.md`.

Known VIC differences, each still to be swept against VICE: a sprite collision in the
first lines of a frame, found on demand, can differ from what the picture later shows
(the replay starts the frame from the last frame's end, the picture from
its last line); the VIC starts at power-on in
idle state (VICE starts in display state), which shows only in the first frame or with
own ROMs; the glue's bank 3 between banks 1 and 2 holds for the VIC's own fetches, not
for an idle-bus read in the next cycle. A badline begun late is fetched at the CPU's next
read: driving the bus with `tick()` alone (no CPU) postpones it. Each read of $D01E/$D01F
redraws the line up to its cycle, so a program polling them in a tight loop runs slower.

## The library (`r65::c64`)

`C64::new` is the machine c64run runs: the real-chip CPU, the 8521 CIAs and the 8580
SID of VICE's default C64C, power-on RAM from seed 1 (`C64::with_seed` for another).
The options of c64run are fields and calls on it (`m.bus.set_old_cias(true)`,
`m.bus.drive`, `m.cpu.real_chip = false` for py65's CPU):

```rust
use r65::c64::{Roms, C64, CYCLES_PER_FRAME};
let mut m = C64::new(Roms::find()?);              // VICE's ROMs, or $R65_C64_ROMS
let prg = std::fs::read("game.prg")?;
m.autostart_like_vice(&prg)?;                      // LOAD and RUN when VICE would
m.run_until(m.bus.clock + 100 * CYCLES_PER_FRAME); // 100 frames
m.bus.joy2 = !0x10;                                // fire held (bits low = pressed)
m.run_until(m.bus.clock + 10 * CYCLES_PER_FRAME);
println!("score byte: {}", m.bus.peek(0x0400));    // what the CPU sees there
print!("{}", m.screen_text());
m.save_png(std::path::Path::new("shot.png"))?;     // VICE's screenshot size and colours
```

An input script that changes disks (`Script::changes_disks`) needs a drive in the machine
(`m.bus.drive`, `drive1541::Drive1541`), and its images read before the first step:
`script.read_disks(&mut m, first, |name| std::fs::read(name)...)`, where `first` is the name
of the disk that is in the drive already.

`m.bus.peek_bank(Bank::Io, addr)` reads a chip whatever $01 says (its registers as they
stand; `m.bus.read_copy_bank` as a read would see them), `m.reset_cpu()` resets the CPU
with the machine keeping time (not the chips: no reset button yet), `m.watch` collects
the moments the CPU reaches given addresses (`m.hits`), `m.run_until_pc(addr, max)` runs
to one (`Labels::addr("name")` looks a label up), `m.bus.queue_keys(b"RUN\r")` types,
`m.screen_text_shown()` reads the screen in the character set the VIC shows. A `C64` can
be cloned, sound renderer and drive included: save a moment and go back to it.

**Running for a length.** `m.run_for(cycles)`, `m.run_frames(n)`, and
`m.run_to_next(addr, max)`: on to the CPU's *next* arrival at `addr`, also from `addr`
itself. To look at a game once per frame, stop at code that runs once per frame (its
raster interrupt, the top of its main loop), not at a clock value: there the game's
variables belong together, while after `run_frames(1)` they may be half updated.

**One routine alone.** `Mpu::call(&mut mem, addr, max)` runs a routine until it returns
and gives its cycles; a JAM, the limit, or a routine that takes its return address off the
stack is an error with the address. Any `Bus` will do, a plain `[u8; 65536]` too.

**Who wrote that?** `m.log_writes(addr, len)`, run, then `m.take_writes()`: the lines of
`--watch` as data. `m.stop_log()` ends it.

**States as data.** `m.save_state()` gives bytes, `C64::load_state(&bytes, Roms::find()?)`
a machine that runs on exactly as the saved one would, also from the middle of a
frame or of a disk access. The ROMs are not in the bytes (a state names the
ones it was made with, others are refused). While sound is recorded (`start_audio`) the
recorder's filter is in them, not the samples so far. `m.state_hash()` is one number for the
machine's state, `m.state_diff(&mut other)` names what differs (`ram $0400: 20 -> 01`); the
sound recorder is in neither. For
going back within one program a clone is much faster. Bytes load only into the
version of the format that wrote them.

**Input scripts.** `r65::input::Script::parse(text)?` reads what `--input` takes;
`script.run_until(&mut m, clock)` runs the machine with it, `script.happened()` and
`script.waiting()` tell what came and what did not.

src/bin/c64run.rs is the longest example.

## The explorer (`explore`)

Can this level be won? What is the shortest way, and from where can it never be won any
more? `explore` answers by running the program's own code for every input in every state
it can reach. A short text file says how a step is made, what the player can do, which
bytes make up a state, and what counts as won:

```sh
explore examples/explore/flat.txt
```

It works on one routine in flat memory (fast) or on the whole C64, and it checks the
description too: a byte that matters but was left out is named. "Can't be reached" is said
only after a complete search without such a byte, and a way to the goal is played through
from the start before it is shown. [examples/explore](examples/explore/README.md) has a demo
puzzle, `explore --help` prints the help, `r65::explore` is the same as a library.

Too many states to see them all? `explore --best` tries versions instead: each goes on from a
kept moment with inputs by dice, and the best moments by your `score` line are where the next
ones begin. It can start from a machine saved with `c64run --save-state`, steps can last a
varying number of frames, and the way found is an input script, played again from the start
and compared before it is shown. What it does not find may still be there: it says so.

```sh
explore examples/explore/best.txt --best --script way.in
```

## Asking backwards (`c64back`)

`c64back` takes c64run's program, disk, input and machine options, runs to the same end and then answers
questions about the way there:

```sh
cargo build --release --bin c64back
target/release/c64back game.prg --labels game.lbl --frames-after-start 300 -c "pixel 100,50; from #1"
target/release/c64back game.prg --input play.in      # asks for commands: `help` lists them
```

| Question | Answer |
|---|---|
| `pixel 100,50` | which layer it shows (border, sprite, text or bitmap), and each byte and register that made it so, as the VIC had it in that cycle, with the instruction that wrote it |
| `who $0400 5` | the last five writes to a byte: instruction, label, frame, line, cycle, old and new value (`INC` and its like write twice, which counts as one) |
| `from $0400`, `from a`, `from #3` | where the value came from, step by step, back to a constant, a loaded byte, a chip or a transfer of the RAM expansion |
| `stack` | the bytes on the stack, and who pushed each |
| `go f120`, `back`, `forward`, `visit ADDR`, `next ADDR` | another moment: a frame, one instruction, the last or next time an address ran |
| `trace 20`, `regs`, `peek`, `disasm`, `text`, `shot FILE.png` | what ran before it, and the machine as it was |

`from` goes on while one thing that varies leads to the next. Where two or more go in (`ADC` of two variables)
it says so, lists them with numbers, and `from #n` follows one. A table's index counts when the value read
is itself constant. It doesn't follow decisions: that a branch was taken or a routine not called is never
named as a cause. `trace` and `visit` help there. The other limits: code that a program
puts in place and later changes with the very same store instruction can be taken for unchanged, writes in the 1541's own memory aren't
recorded, a chip's input ("read from the chip: a CIA timer") is an end, so is what a transfer brought from the RAM expansion, a script's
`@read` line that changes the very byte being read is seen a moment too early or too late, and a run that jams is
recorded up to the JAM. Lists end at 65,536 lines.

Every answer is checked against the machine where that is possible: a part of a pixel whose byte, found by going
back, is not the byte the VIC used is marked as such (`"fits": false`;
`"checked": false` where there was nothing to compare with). `--json` gives one object a line, always with
`answer` (its kind) and `text`, and nothing else.

Nothing is slowed down when nobody asks. A recording keeps the machine every few frames (up to 240 of
them, 120 with a drive; 150 to 250 MB at most; with a large RAM expansion or many disks fewer, up to about 1 GB) and runs the piece in question again. As a library: `r65::back`,
`Recording` for the answers as data and `Session` for the commands.

## Not done yet

- 65C02 (`mpu65c02.py`) and the monitor.

## License

GPL-2.0-or-later (`COPYING`). Parts of r65 are derived from GPL code: `src/sid.rs` (with
`src/resid/`) and `src/sidsound.rs` from reSID, `src/psid.rs`, `src/vicdraw.rs`,
`src/via.rs`, `src/drive1541.rs`, `src/gcr.rs`, `src/reu.rs`, `src/cart.rs`,
`src/vicerand.rs`, `src/colorram.rs` and parts of `src/c64.rs` from VICE 3.10;
`NOTICE` names the sources and their authors.

The 6502 core is a port of py65, Copyright (c) 2008-2026, Mike Naberezny and
contributors, BSD-3-Clause: see `LICENSE-py65` (and `reference/LICENSE.txt` for the
vendored copy). That notice is kept. `src/p64.rs` is translated from Benjamin Rosseaux's
P64 reference implementation and `src/eapi.rs` holds Thomas Giesel's EasyFlash driver, both
under the zlib licence; their notices are in the files and must stay there.

The kayak game in `examples/wildwasser/` is given to the public domain (CC0 1.0); the programs around
it have r65's licence. See its README.

No ROMs are included: the C64 and 1541 ROMs are read at run time from a VICE install.
