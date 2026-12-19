; sprite 0 switched on in the cycle of the chip's first sprite DMA check: $D015 is written
; in eight lines 24 apart, at a cycle one later each time (the wait for the line costs
; 0-6 cycles, the same in every frame). The writes in lines 88 and 136 land in the cycle
; the first check (the chip's cycle 55) has just passed, so only the second (56) sees it:
; BA has been low for three cycles only when the sprite's first byte is due, and the
; VIC takes it off the bus ($FF) instead of from RAM. Line 112 is the normal case.
;   acme -f cbm -o late0.prg late0.asm
*= $0801
!byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,$00,$00,$00
*= $080d
start: sei : lda #$7f : sta $dc0d : sta $dd0d
  ldx #0
sd: lda #$81 : sta $0340,x : lda #$42 : sta $0341,x : lda #$24 : sta $0342,x : inx : inx : inx : cpx #63 : bne sd
  lda #13 : sta $07f8 : lda #$80 : sta $d000 : lda #0 : sta $d010 : sta $d017 : sta $d01c : sta $d01d : sta $d015
  lda #7 : sta $d027 : lda #$1b : sta $d011
loop:
  lda #64 : sta $d001 : lda #0 : sta $d015 : lda #1 : ldx #64
w0: cpx $d012 : bne w0
  nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : sta $d015
a0: nop
  lda #88 : sta $d001 : lda #0 : sta $d015 : lda #1 : ldx #88
w1: cpx $d012 : bne w1
  bit $ea : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : sta $d015
a1: nop
  lda #112 : sta $d001 : lda #0 : sta $d015 : lda #1 : ldx #112
w2: cpx $d012 : bne w2
  nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : sta $d015
a2: nop
  lda #136 : sta $d001 : lda #0 : sta $d015 : lda #1 : ldx #136
w3: cpx $d012 : bne w3
  bit $ea : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : sta $d015
a3: nop
  lda #160 : sta $d001 : lda #0 : sta $d015 : lda #1 : ldx #160
w4: cpx $d012 : bne w4
  nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : sta $d015
a4: nop
  lda #184 : sta $d001 : lda #0 : sta $d015 : lda #1 : ldx #184
w5: cpx $d012 : bne w5
  bit $ea : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : sta $d015
a5: nop
  lda #208 : sta $d001 : lda #0 : sta $d015 : lda #1 : ldx #208
w6: cpx $d012 : bne w6
  nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : sta $d015
a6: nop
  lda #232 : sta $d001 : lda #0 : sta $d015 : lda #1 : ldx #232
w7: cpx $d012 : bne w7
  bit $ea : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : nop : sta $d015
a7: nop
  jmp loop
