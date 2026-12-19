# Changelog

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
