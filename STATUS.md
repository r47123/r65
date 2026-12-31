# Status

r65 is a fast, repeatable test bench for C64 programs: run a program headless, drive it
by script, check its screen, memory, timing and sound, and get the same result as VICE
3.10 (x64sc). VICE stays the judge; r65 is for running thousands of checks that would
take VICE hours.

## Done (0.4.0)

| Area | State | Pinned by |
|---|---|---|
| 6502 core, py65 mode | py65's registers, cycles and memory accesses, step for step | `tests/oracle.rs`, `tests/generated.rs`, `tests/klaus.rs` |
| 6502 core, real-chip mode | every bus cycle of all 256 opcodes as the NMOS chip | `tests/harte.rs` (Tom Harte's 2.56 M cases) |
| Assembler / disassembler | py65's one-line assembler, disassembler and address parser, to the character, errors included | `tests/asm.rs` (31,844 recorded py65 cases) |
| Python module `r65py` (experimental) | py65's `MPU` interface, same access order | `python/test_vs_py65.py` |
| C64 timing | BA stalls, badlines (also begun or taken back mid-line), interrupts, CPU port: VICE's cycles | `tests/vice_timing.rs` |
| Machines | PAL and NTSC, old and new VIC, both CIAs and SIDs | `src/c64.rs`, VICE's test bench (by hand) |
| Expansion port | REU, cartridges, memory expansions | `src/reu.rs`, `src/cart.rs`, VICE's test bench (by hand) |
| Explorer | searches a program's states: reachable, shortest way, dead ends; `--best` keeps the best of many versions where there are too many states | `tests/explore.rs`, `tests/best.rs` |
| Saved states | the whole machine as bytes, in mid-frame and mid-LOAD; `c64run --save-state`, `--load-state` | `tests/foundation.rs`, `tests/states.rs` |
| Asking backwards | `c64back`: who wrote a byte, where a value came from, what a pixel is made of | `tests/back.rs` |
| The commands themselves | what `c64run`, `c64back` and `explore` answer and refuse, run as programs | `tests/commands.rs` |
| Power-up state | RAM pattern, colour RAM table, floating bits, open bus; VICE's random numbers with the same seed (`--seed N` = `x64sc -seed N`) | `tests/vice_timing.rs` |
| CIAs | 8521 and 6526 on Lorenz's delay-stage model; time-of-day clocks as VICE's | `tests/lorenz.rs` (all 262 programs, both chips), `tests/vice_timing.rs` |
| VIC | per-cycle draw pipeline (8565, 6569), register changes mid-line, sprites (DMA, crunch, late start), collisions, C64C glue chip: VICE's pictures pixel for pixel | `tests/vice_timing.rs`, `tools/vic-stress.py` |
| SID | registers, envelopes, oscillators, combined waveforms read as in VICE; `--wav` is VICE's wav sample for sample (6581 and 8580) | `tests/vice_timing.rs` |
| `.sid` tunes | PSID/RSID with VICE's PSID driver | `tests/psid.rs` |
| 1541 | true drive emulation: KERNAL LOAD and SAVE are VICE's, cycle for cycle (SAVE through VICE's 16 MHz read/write circuit model); a .d64 boots as `x64sc -autostart` boots it; .g64 and .p64 images; changing disks with VICE's delays | `tests/drive.rs` |
| Tools | `c64run` scripted input, text milestones, checks, `--profile` cycle budget per routine, `--trace`; `tools/vice-compare.sh`, `tools/vice-trace.sh`, `tools/vice-diff.py` against VICE | |

## Open

- py65's 65C02 (`mpu65c02.py`) and monitor.
- 1541: no .p64 writing, no second drive. No 1571 or 1581.
- `.sid`: MUS files, BASIC RSIDs, 2SID/3SID tunes.
- The first C64's discrete glue logic.
- CIAs: the serial port as an input, CNT and FLAG; VICE's order of two TOD ticks in the
  same cycle. Tape, freeze buttons.
- Not pinned by a VICE recording yet: a sprite switched off in cycle 55.
- VIC: the known differences listed in the README ("Known VIC differences").
