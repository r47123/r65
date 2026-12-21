; a badline begun at about cycle 20 of line $80 by STA $D011 at $9FFD: the CPU's next
; opcode is BASIC ROM's at $A000 ($94), the RAM under it holds $07. The three $FF
; characters take their colour from one of them. ROM's $94 $E3 is STY $E3,X: with X=$1E
; it writes Y=$36 to $01, BASIC goes out, and the next opcode comes from RAM: JMP back.
*= $0801
!byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,$00,$00,$00
*= $080d
        sei
        lda #$7f : sta $dc0d : sta $dd0d
        ldx #0
fill    lda #$01 : sta $0400,x : sta $0500,x : sta $0600,x : sta $06e8,x
        lda #$0e : sta $d800,x : sta $d900,x : sta $da00,x : sta $dae8,x
        inx : bne fill
        lda #$8d : sta $9ffd : lda #$11 : sta $9ffe : lda #$d0 : sta $9fff
        lda #$07 : sta $a000 : lda #$ea : sta $a001
        lda #$4c : sta $a002 : lda #<back : sta $a003 : lda #>back : sta $a004
frame   lda #$37 : sta $01
        lda #$1b : sta $d011
        ldx #$80
w       cpx $d012 : bne w
        nop : nop : nop
        ldx #$1e : ldy #$36 : lda #$18
        jmp $9ffd
back    lda #$1b : sta $d011
        ldx #$f0
w2      cpx $d012 : bne w2
        jmp frame
