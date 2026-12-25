; Sprite 2's fetch stalls the CPU at the end of a line; a CIA timer interrupt falls just before
; or in that stall and the next line's raster interrupt a few cycles later. The loop and the
; timer move, so that they meet in many ways; the handler sums up the interrupted addresses.
;   acme -f cbm -o two_irqs_stall.prg two_irqs_stall.asm
;   python3 -I tools/vice-diff.py tests/data/vice/two_irqs_stall.prg --find --cycles 8000000
* = $0801
  !byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,$00,$00,$00
  sei
  lda #$7f
  sta $dc0d
  lda $dc0d
  lda #$35
  sta $01
  lda #<irq
  sta $fffe
  lda #>irq
  sta $ffff
  ldx #$3f
  lda #0
- sta $0340,x        ; an empty sprite
  dex
  bpl -
  sta $02
  sta $04
  sta $05
  sta $06
  lda #$0d
  sta $07fa
  lda #$04
  sta $d015          ; only sprite 2
  lda #155
  sta $d005
  lda #170           ; raster interrupt: line 170
  sta $d012
  lda #$1b
  sta $d011
  lda #<19655        ; timer A: once a frame (19656 cycles)
  sta $dc04
  lda #>19655
  sta $dc05
- lda $d012
  cmp #168
  bne -
- lda $d012
  cmp #169
  bne -
  ldx #7
- dex
  bne -
  lda #$11
  sta $dc0e          ; it fires in line 169, before sprite 2's fetch, and moves on from there
  lda #$81
  sta $dc0d
  sta $d01a
  sta $d019
  cli
loop
  lda $02            ; 3 cycles
  and #$02           ; 2
  beq loop           ; 3, taken, same page
irq
  pha
  txa
  pha
  tsx
  lda $0104,x        ; the interrupted address, summed up: one different interrupt stays visible
  clc
  adc $04
  sta $04
  bcc +
  inc $05
+ inc $06
  ldx #<19655
  lda $06
  and #$07
  sta slide+1
  bne +
  inx                ; every 8th frame the timer comes one cycle later
+ stx $dc04
  clv
slide
  bvc *+2            ; 0-7 cycles less: the loop's phase goes through all 8
  !byte $c9,$c9,$c9,$c9,$c9,$c9,$c5,$ea
  lda #$01
  sta $d019
  lda $dc0d
  pla
  tax
  pla
  rti
