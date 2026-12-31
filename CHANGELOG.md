# Changelog

## 0.4.0

Ask a run backwards, keep the best of many versions, go on from a saved machine, and change
disks. Behaviour changes are marked **changed**.

New:
- `c64back` takes a run of `c64run` and answers questions about the way there: which
  instruction wrote this byte, where the value came from, what this pixel is made of and
  who put it there, what is on the stack. By command, `-c "pixel 100,50; from #1"` or
  `--json`; as a library, `r65::back` (new: its names may still change).
- `explore --best` tries many versions from the best moments it has kept, for programs with
  too many states to see them all. The way it finds is an input script, played again from
  the start and compared. It is the best found, not a proof that there is no better one.
- `explore` descriptions can start from a saved machine (`load FILE`) and step by frames
  (`step frames N`), also in the complete search.
- `c64run --save-state FILE` and `--load-state FILE`: go on from a saved machine, exactly as
  the first run would have.
- `disk FILE` and `disk -` in an input script change the disk while the program runs, with
  VICE's delays; `--disks-out DIR` writes every disk of the run.
- Library: `C64::png` gives the picture `save_png` writes as bytes.

Fixed:
- `--disk-out` has what the head was still writing when the run ended.
- `@read` in an input script counts the CPU's reads only, not those of a RAM expansion's
  transfer; two `@read` lines can both happen in one instruction; one that happens in the
  run's last instruction is reported so.
- `--input-log` has what was put in just before the run ended at its last `--until-text`.
- `--disk` without a program, and `--profile`, read their file once (it can be a pipe).
- `explore` finds the goal, and what loses, also between the parts of an input
  (`joy2 fire / joy2 -`); inputs that write VIC registers no longer end a search of the whole
  C64; `type "READY for 1"` and `a=3` are read as they should be.
- The help's `\&` for `--expect-text` was printed with one backslash too many.

Changed:
- **changed:** saved states have a new format (6). States of 0.3.1 and older are refused with
  a sentence; make them again. Files over 256 MB are refused too.
- **changed:** a `save_state` during a sound recording keeps the recorder's filter, and the
  loaded machine records on.
- **changed:** `r65::c64::Write` has three more fields: `dma` (a transfer of the RAM expansion
  wrote), `poked` (one that a poke into the expansion's registers started) and `stored` (false
  where a cartridge or the expansion took it); `--watch` says the first and the last.
  A transfer's write to $00 or $01 is one to the RAM there, no longer to the processor's port.
- **changed:** `r65::input::Action` has a new variant, `Disk`: a `match` over all of them needs
  it. A script with such lines needs `Script::read_disks` before the first step.
- **changed:** `state_hash` and `state_diff` take the ROMs in: other numbers than in 0.3.1, and
  two machines with different ROMs are different.
- **changed:** a result is not written over a file that the run reads (its program, disks,
  scripts, labels …), nor over another result: refused before the run, or at the latest as
  it is written. Two may be named on purpose: the only disk with `--disk-out`, the loaded
  state with `--save-state`. `explore` does the same for its description and the files that
  names.
- **changed:** `--ntsc` together with `--ntsc-old`, input scripts of more than 16 MB together,
  and labels and descriptions of more than 16 MB are refused.
- **changed:** `explore` refuses an address past $FFFF (`have+4294967295` was taken round the
  end), an option where a file name should be, and `--memory` past what a number holds.

## 0.3.1

Documentation and examples; the emulator, `c64run`, `explore` and the library are those of 0.3.0.

- The README begins with what `c64run` is for, a one-line install and a block to paste into
  the instructions of an AI coding agent.
- `examples/c64-test/`: a small game, a joystick script and a test to copy.
- `examples/wildwasser/`: one moment of a kayak game, copied 1,000 times and steered
  differently in every copy.

## 0.3.0

More machines, the expansion port, copy-protected disks, and a search through a program's
states. VICE's own test bench (its 1,405 tests for the C64, run by hand): 1,275 pass, 94
fail, and VICE's published results list all 94 as failed for x64sc too; 34 have no
reference picture, 2 were not run. Behaviour changes are marked **changed**.

The explorer (new):
- `explore DESCRIPTION` runs a program's own code for every input in every state it can
  reach: can the goal be reached, the shortest way, and the states from which it can't be
  reached any more. In 64 KB of flat memory or on the whole C64. It names a byte that
  matters and was left out of the description. `r65::explore` is the same as a library,
  `examples/explore/` a demo puzzle.

Machines and hardware (each modelled on VICE's):
- `--old-vic` (6569), `--ntsc` (8562, with `--old-vic` the 6567R8), `--ntsc-old` (6567R56A).
- `--reu KB`: a RAM expansion unit, 128 KB to 16 MB.
- `--cart FILE.crt`: 8K, 16K, ultimax, Action Replay, Atomic Power, Retro and Nordic
  Replay, EasyFlash, Super Games, Pagefox. No freeze buttons; flash writes are not saved.
- `--expansion`: georam, dqbb, ramcart, isepic, plus60k.
- `--disk` takes .g64 and .p64 images; .p64 is read only.
- `--disk-out` says so when a written track has no room in the image.
- The CIAs' serial port sends, with its interrupt. The light pen line.

Emulation:
- **changed:** the collision interrupt comes in the cycle of the pixel (before: at the next
  read or the line's end).
- Interrupts that arrive while the VIC holds the CPU are taken as in VICE.
- Collisions cost 5 to 15 % of the speed instead of a factor of 3.5. A run without
  them is about 10 % slower than in 0.2.

c64run:
- Input that waits: `@"PRESS FIRE" joy2 fire`, `@label:3 joy2 left`, `@read:$dc00:50 ...`,
  `+5 joy2 -`; `poke` in scripts; several `--input`; `--input-log`.
- `--watch ADDR[:COUNT]`: every write, with its cycle and instruction. `--poke`,
  `--dropped`, `--text-every`, `--peek-every`; ranges `N:FROM-TO`.
- The text of split screens; `A & B` in one frame, `{$51}` screen codes.
- Addresses are written the same way in every option, labels included.
- **changed:** a LOAD from disk that fails no longer ends the run at once: picture, text
  and RAM show why, and the exit code is 1.

Library:
- `Mpu::call` (one routine, with its cycles), `run_for`, `run_to_next`, `log_writes`.
- `save_state`, `load_state`, `state_hash`, `state_diff`; `r65::input::Script`;
  `r65::screen`.
- `set_video`, `set_old_vic`, `set_reu`, `set_cart`.

Tools:
- `vice-compare.sh --input` and `--poke` give VICE the same input at the same instruction
  (`vice-input.py`). `vice-diff.py` compares the picture too. `frame-diff.py`: the first
  frame at which two series of pictures part.

## 0.2.0

Fixes and tools from a round of real-world use: games, demos, music, a library bot, disk
archives, three CPU architectures. Behaviour changes are marked **changed**.

Emulation (each now matches VICE 3.10 x64sc, pinned by a test):
- $D01E/$D01F read mid-line see the collisions of the pixels drawn up to that cycle; a
  read clears the register one cycle later, as in VICE.
- A raster compare written for the current line in its last cycle raises no interrupt.
- **changed:** a .d64 given instead of a program boots as `x64sc -autostart DISK.d64`
  boots it (VICE's checks and moment, LOAD and RUN on VICE's cycle; the program starts
  ~808,000 cycles later than in 0.1). `--file NAME` loads a named file; `--quick-start`
  keeps the old start at READY.
- **changed:** typed keys go through VICE's keyboard queue (10 at a time, flushed at each
  frame start, held until VICE's KERNAL deadline).
- Late-badline $FF characters take the colour of RAM at the next opcode.
- D64 write-back as in VICE; images of 35-42 tracks accepted. CIA2 $DD00 without a drive
  and the drive's VIA1 port B read as in VICE. A jammed CPU stays stopped in py65 mode.

c64run:
- `--help` / `-h`.
- **changed:** `--until-text` milestones are strict: each must appear after the previous
  one was found, so two texts drawn on the same screen can't both be milestones. A failed
  milestone now lists which later texts appeared, and when.
- **changed:** `--shots-every` names pictures by the frame counted from the program start,
  like every other per-frame option. New `--frames-after-start N`; the usage explains the
  two clocks.
- **changed:** input scripts: files split on newlines only, `#` comments run to the end of
  the line, errors give the file's line. `type "..."` keeps `;` and `#`, has any length,
  and takes escapes (`{$a0}`, `{shift-space}`, `{return}`, cursor keys ...). Keys `comma`
  and `semicolon`; joystick directions join with `+` or `,`. A long inline script is no
  longer taken for a file name.
- `--text` decodes with the character set the VIC shows.
- **changed:** the `cpu:` line is in hex; `--trace` adds SP and P.
- `--disasm ADDR|LABEL[:N]`; `--peek io:ADDR` / `ram:ADDR` read the chips or the RAM below.
- cc65 labels: real names win over `Lxxxx`/`__X__` in `--profile`.
- **changed:** PNGs are compressed (about 50x smaller, same pixels).
- A closed stdout (`| head`) ends the run quietly.

Library:
- **changed:** `C64::new` builds c64run's machine (real-chip CPU, 8580).
- `C64`, `C64Bus`, `Drive1541` and `sid::Audio` are `Clone` (save and rewind a machine);
  `run_until_pc`; `Labels::addr`, `at`, `names`.
- `C64::reset_cpu()`: the CPU's reset with the bus in the CPU's mode (the chips are not
  reset; a full reset-button reset is still open).
- `r65py`: memory interop reworked; ValueError on bytes out of range; nested calls refused.
- The assembler and parser are linear on long input.

Tools and setup:
- `vice-compare.sh` prefers offset 0 on a tie and says so; `vice-compare.sh` and
  `vice-trace.sh` run VICE with `-seed 1` (placed after `-default`: right after it VICE's
  power-on RAM differs). `vice-trace.sh` exits 1 on a difference, has `--keep`, leaves no
  `monitor.log`. `vice-diff.py` reads colour RAM and the VIC from the chips and takes a .d64.
- `vice-trace.sh` compares drive addresses too (`8:ADDR`, `--disk DISK.d64`; VICE works on
  copies of the program and the disk) and checks its arguments.
- ROMs: `R65_C64_ROMS` may hold the 1541 ROM too; VICE's Linux folders and
  `~/.local/share/vice` are searched; the error names the four files.
- `rust-version = "1.88"`. A missing Lorenz data set shows as skipped in plain
  `cargo test` output.
- README: a quick start near the top, a library section, the two clocks.

## 0.1.0

First public release.

- NMOS 6502 core ported from py65 (py65 mode), plus a cycle-exact real-chip mode
  (undocumented opcodes, every bus cycle).
- py65's one-line assembler, disassembler and address parser (`r65::assembler`,
  `r65::disassembler`, `r65::addressing`), identical to py65 on 31,844 recorded cases,
  errors included.
- `r65py`: Python module with py65's `MPU` interface (experimental).
- `c64run`: headless C64 (8565 VIC, 8521/6526 CIAs, SID with reSID's analogue side,
  true 1541 drive emulation, PSID/RSID player), timed against VICE 3.10 x64sc.
- Tools to compare runs with VICE: `vice-compare.sh`, `vice-trace.sh`, `vice-diff.py`,
  `vic-stress.py`.
