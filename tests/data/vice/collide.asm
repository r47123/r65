; collide.asm - when does a sprite collision show in $D01E/$D01F, and what does a read
; clear? VICE sets the bits as it draws the pixels, and clears a register one cycle after
; the read, after that cycle's draw: the collisions of that draw are lost.
; Sprites 0 and 1: one pixel each (row 7, the left pixel), both at X 100, Y $81, so both
; collide with each other and with the foreground (reverse spaces), all in the draw of one
; cycle on line $89. On line $89 register REG is read at cycle c, one cycle later every
; frame (cmp slide), after reads on line $86 that clear both. "got" is traced: A = what
; that read saw. Then "got2" reads the other register (never cleared on line $89) and
; "got3" REG again: a read one cycle before the collision's draw leaves nothing.
; Build with -DREG=$d01e or -DREG=$d01f.
NH = 1
!ifndef DP { DP = 86 }
!ifndef REG { REG = $d01f }
OTHER = REG XOR 1
!source "irq_base.asm"
lines   !byte $84
modes   !byte 0
hlo     !byte <h_col
hhi     !byte >h_col
fc = $f4

init    lda #$1b
        sta $d011
        ldx #0
-       lda #$a0                ; reverse space: all foreground
        sta $0400,x
        sta $0500,x
        sta $0600,x
        sta $0700,x
        lda #1
        sta $d800,x
        sta $d900,x
        sta $da00,x
        sta $db00,x
        inx
        bne -
        ldx #62
        lda #0
-       sta $3e00,x
        dex
        bpl -
        lda #$80
        sta $3e00 + 21          ; row 7, one pixel
        lda #$f8
        sta $07f8
        sta $07f9
        lda #100
        sta $d000
        sta $d002
        lda #$81
        sta $d001
        sta $d003
        lda #0
        sta $d010
        lda #3
        sta $d015
        lda #2
        sta $d027
        sta $d028
        lda #0
        sta fc
        rts

        !align 255, 0, 0
slide   !fill 64, $c9
        !byte $c5, $ea
        lda REG                 ; on line $89, cycle c
got     sta $0340
        +delay 130
        lda OTHER
got2    sta $0341
        +delay 130
        lda REG
got3    sta $0342
        inc fc
        jmp next

h_col   lda $d01f               ; clear both (line $86, nothing drawn yet)
        lda $d01e
        lda fc
        and #63
        eor #63
        sta jv+1
        +delay 36 + DP
jv      jmp slide
