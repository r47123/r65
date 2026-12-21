# Changelog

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
