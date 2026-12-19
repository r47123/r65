; the VIC bank ($DD00) switched at cycles that move along the line: 160 writes per frame
; cycle through banks 2, 3, 1, 3, 0, 3 with 0-6 NOPs between them, over text in all four
; banks (a different character pattern in each) and eight sprites, four Y-expanded.
; On the C64C's glue chip (VICE's default) a switch between banks 1 and 2 ($4000/$8000)
; shows bank 3 ($C000) to the VIC for one cycle.
;   acme -f cbm -o bank.prg bank.asm
*= $0801
!byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,$00,$00,$00
*= $080d
start: sei : lda #$7f : sta $dc0d : lda #0 : sta $d015 : lda #3 : sta $dd02 : lda #$34 : sta $01
  ldx #0 : lda #$0f
- sta $1000,x : inx : bne -
  ldx #0 : lda #$f0
- sta $5000,x : inx : bne -
  lda #0 : ldx #0 : - sta $4400,x : sta $4500,x : sta $4600,x : sta $4700,x : inx : bne -
  ldx #0 : lda #$3c
- sta $9000,x : inx : bne -
  lda #0 : ldx #0 : - sta $8400,x : sta $8500,x : sta $8600,x : sta $8700,x : inx : bne -
  ldx #0 : lda #$c3
- sta $d000,x : inx : bne -
  lda #0 : ldx #0 : - sta $c400,x : sta $c500,x : sta $c600,x : sta $c700,x : inx : bne -
  lda #0 : ldx #0 : - sta $0400,x : sta $0500,x : sta $0600,x : sta $0700,x : sta $d800,x : sta $d900,x : sta $da00,x : sta $db00,x : inx : bne -
  lda #$35 : sta $01 : lda #1 : ldx #0 : - sta $d800,x : sta $d900,x : sta $da00,x : sta $db00,x : inx : bne -
  lda #$14 : sta $d018 : lda #$1b : sta $d011 : lda #$08 : sta $d016 : lda #0 : sta $d021 : lda #3 : sta $dd00
  lda #24 : sta $d000 : lda #64 : sta $d001
  lda #64 : sta $d002 : lda #73 : sta $d003
  lda #104 : sta $d004 : lda #82 : sta $d005
  lda #144 : sta $d006 : lda #91 : sta $d007
  lda #184 : sta $d008 : lda #100 : sta $d009
  lda #224 : sta $d00a : lda #109 : sta $d00b
  lda #8 : sta $d00c : lda #118 : sta $d00d
  lda #48 : sta $d00e : lda #127 : sta $d00f
  lda #$ff : sta $d015 : lda #$a5 : sta $d017
  lda #$34 : sta $01 : ldx #63 : - txa : eor #$5a : sta $0340,x : dex : bpl - : lda #13 : ldx #7 : - sta $07f8,x : dex : bpl - : lda #$35 : sta $01
  lda #$34 : sta $01 : ldx #63 : - txa : eor #$5a : sta $4340,x : dex : bpl - : lda #13 : ldx #7 : - sta $47f8,x : dex : bpl - : lda #$35 : sta $01
  lda #$34 : sta $01 : ldx #63 : - txa : eor #$5a : sta $8340,x : dex : bpl - : lda #13 : ldx #7 : - sta $87f8,x : dex : bpl - : lda #$35 : sta $01
  lda #$34 : sta $01 : ldx #63 : - txa : eor #$5a : sta $c340,x : dex : bpl - : lda #13 : ldx #7 : - sta $c7f8,x : dex : bpl - : lda #$35 : sta $01
loop: lda #$50
w: cmp $d012 : bne w
  lda #2 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #1 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #1 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #1 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #0 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #0 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #0 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #2 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #2 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #2 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #1 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #1 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #1 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #0 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #0 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #0 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #2 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #2 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #2 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #1 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #1 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #1 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #0 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #0 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #0 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #2 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #2 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #2 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #1 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #1 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #0 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #1 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #0 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00
  lda #0 : nop : sta $dd00
  lda #3 : nop : nop : sta $dd00
  lda #2 : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : nop : sta $dd00
  lda #0 : sta $dd00
  lda #3 : nop : sta $dd00
  lda #2 : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : sta $dd00
  lda #1 : nop : nop : nop : nop : sta $dd00
  lda #3 : nop : nop : nop : nop : nop : sta $dd00
  lda #3 : sta $dd00 : jmp loop
