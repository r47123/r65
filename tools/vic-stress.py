#!/usr/bin/env python3
"""Generate a C64 program (acme source) that writes VIC registers at pseudo-random cycles,
mid-line, to compare r65's picture with VICE's.

    python3 tools/vic-stress.py SEED VARIANT OUT.asm [CLASSES]
    acme -f cbm -o OUT.prg OUT.asm

Two bursts of 1700 writes (`lda #v : nop.. : sta reg`) run in turn, one per frame, from
raster line $3c on. Variant a writes colours, $D016, $D018, $D011 (X scroll and mode
bits), sprite X/MSB/priority/multicolour/X expansion, sprite colours and the VIC bank
($DD00). Variant b also changes the Y scroll, sprite Y and $D015 (badlines begun and taken
back, sprite DMA switched on in its last cycle). Variant c is b with $D017 (Y expansion
cleared mid-sprite, sprite crunch). CLASSES (joined by +) keeps only some registers:
col d016 d018 d011 sx smode scol bank d017 d015 sy.

All RAM the VIC can see is filled first: VICE powers its RAM up with a pattern, r65 with
zeros. Compare at a fixed cycle count with tools/vice-compare.sh; the programs in
tests/data/vice/stress_*.prg are made by this script (see tests/vice_timing.rs).
"""
import random, sys
seed, variant, out = int(sys.argv[1]), sys.argv[2], sys.argv[3]
rnd = random.Random(seed)
BURSTS, WRITES = 2, 1700

ONLY = sys.argv[4] if len(sys.argv) > 4 else None
CLASSES = {'col': [0xd020, 0xd021, 0xd022, 0xd023, 0xd024], 'd016': [0xd016], 'd018': [0xd018],
           'd011': [0xd011], 'sx': [0xd000, 0xd002, 0xd004, 0xd006, 0xd008, 0xd00a, 0xd00c, 0xd00e, 0xd010],
           'smode': [0xd01b, 0xd01c, 0xd01d], 'scol': list(range(0xd025, 0xd02f)), 'bank': [0xdd00], 'd017': [0xd017], 'd015': [0xd015],
           'sy': [0xd001, 0xd003, 0xd005, 0xd007, 0xd009, 0xd00b, 0xd00d, 0xd00f]}
def write(variant):
    if ONLY:
        while True:
            reg, v = write1(variant)
            if any(reg in CLASSES[c] for c in ONLY.split('+')): return reg, v
    return write1(variant)
def write1(variant):
    r = rnd.random()
    if r < 0.12: return 0xd020, rnd.randrange(256)
    if r < 0.24: return 0xd021, rnd.randrange(256)
    if r < 0.30: return rnd.choice([0xd022, 0xd023, 0xd024]), rnd.randrange(256)
    if r < 0.38: return 0xd016, rnd.randrange(256)
    if r < 0.44: return 0xd018, rnd.randrange(256)
    if r < 0.52:
        v = 0x03 | (rnd.randrange(16) << 3)
        if variant == 'b' and rnd.random() < 0.3: v = (v & 0x78) | rnd.randrange(8)
        return 0xd011, v
    if r < 0.66: return 0xd000 + 2 * rnd.randrange(8), rnd.randrange(256)
    if r < 0.70: return 0xd010, rnd.randrange(256)
    if r < 0.74: return rnd.choice([0xd01b, 0xd01c, 0xd01d]), rnd.randrange(256)
    if r < 0.82: return 0xd025 + rnd.randrange(10), rnd.randrange(256)
    if r < 0.86: return 0xdd00, rnd.randrange(4)
    if variant == 'b':
        if r < 0.93: return 0xd001 + 2 * rnd.randrange(8), rnd.randrange(0x30, 0x110) & 0xff
        return 0xd015, rnd.randrange(256)
    if variant == 'c':  # b plus Y expansion: sprite crunch, flip-flops
        if r < 0.90: return 0xd001 + 2 * rnd.randrange(8), rnd.randrange(0x30, 0x110) & 0xff
        if r < 0.95: return 0xd015, rnd.randrange(256)
        return 0xd017, rnd.randrange(256)
    return 0xd020, rnd.randrange(256)

L = []
a = L.append
a('*= $0801')
a('!byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,$00,$00,$00')
a('*= $080d')
a('start: sei')
a('  lda #$7f : sta $dc0d : sta $dd0d : lda #0 : sta $d01a')
a('  lda #3 : sta $dd02')
# fill $8000-$ffff and colour RAM with an LCG (all RAM: $01=$34 while filling)
a('  lda #$34 : sta $01')
a('  ldx #2')
a('z0: txa : eor #$a7 : sta $00,x : sta $0100,x : sta $0200,x : sta $0300,x : inx : bne z0')
a('  ldx #$ff : txs')
a('  lda #$00 : sta $fb : lda #>end : sta $fc : ldy #0 : lda #$5a')
a('fill: sta ($fb),y : asl : bcc + : eor #$1d')
a('+ adc $fb : iny : bne fill : inc $fc : bne fill')
a('  lda #$35 : sta $01')
a('  ldy #0')
a('cf: lda $9000,y : sta $d800,y : lda $9100,y : sta $d900,y : lda $9200,y : sta $da00,y : lda $9300,y : sta $db00,y')
a('  lda $a000,y : sta $0400,y : lda $a100,y : sta $0500,y : lda $a200,y : sta $0600,y : lda $a300,y : sta $0700,y')
a('  iny : bne cf')
# sprites: all on, spread out
for n in range(8):
    a(f'  lda #{(24 + n * 40) & 255} : sta $d0{2*n:02x} : lda #{0x40 + n * 9} : sta $d0{2*n+1:02x}')
a('  lda #$ff : sta $d015 : lda #$a5 : sta $d017 : lda #0 : sta $d010')
a('  lda #$1b : sta $d011 : lda #$c8 : sta $d016 : lda #$14 : sta $d018 : lda #3 : sta $dd00')
a('loop: lda #$3c')
a('w1: cmp $d012 : bne w1')
a('  lda frame : and #1 : tax : cpx #2 : bne + : ldx #0 : stx frame')
a('+ txa : asl : tax : lda tab,x : sta jp+1 : lda tab+1,x : sta jp+2')
a('jp: jmp $0000')
a('done: inc frame')
for n in range(8):  # sprite Y back for the next frame (variant b moves them)
    a(f'  lda #{0x40 + n * 9} : sta $d0{2*n+1:02x}')
a('  lda #$ff : sta $d015 : lda #$1b : sta $d011' + (' : lda #$a5 : sta $d017' if variant == 'c' else ''))
a('  jmp loop')
a('frame: !byte 0')
a('tab: !word ' + ','.join(f'b{i}' for i in range(BURSTS)))
for i in range(BURSTS):
    a(f'b{i}:')
    for _ in range(WRITES):
        reg, v = write(variant)
        nops = rnd.choice([0, 0, 0, 1, 1, 2, 3])
        a(f'  lda #${v:02x}' + ' : nop' * nops + f' : sta ${reg:04x}')
    a('  jmp done')
a('!align 255, 0, 0')
a('end:')
open(out, 'w').write('\n'.join(L) + '\n')
