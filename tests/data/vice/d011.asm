; badlines made and taken back in the middle of a line, at a cycle that moves from frame to frame
;   acme -f cbm -o d011.prg d011.asm
;   acme -DRMW=1 -f cbm -o d011_rmw.prg d011.asm      taken back with DEC $D011 (two writes)
; A raster interrupt in line 70 waits 0-15 rounds, then turns the line it is in into a
; badline (m1 is reached after the VIC has let the CPU go again), makes the next line one
; too and takes that back (m2), in time or not.
* = $0801
!byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,$00,$00,$00
* = $080d
        sei
        lda #$7f
        sta $dc0d
        lda $dc0d
        lda #<irq
        sta $0314
        lda #>irq
        sta $0315
        lda #0
        sta $fb
        lda #$c0
        sta $fc
        ldy #0
        lda #70
        sta $d012
        lda #$1b
        sta $d011
        lda #1
        sta $d019
        sta $d01a
        cli
loop    nop
        lda $02
        bit $0400
        inc $02
        inc $0400
        lda ($fb),y
        clc
        bcc next
next    jmp loop

irq     lda #$ff
        sta $d019
        ldx delay
-       dex
        bpl -
        lda $d012
        and #7
        ora #$18
        sta $d011               ; this line is a badline from now on
m1      lda $d012
        clc
        adc #1
        and #7
        ora #$18
        sta $d011               ; and the next one
!ifdef RMW {
        dec $d011               ; ... or not
} else {
        lda #$1e
        sta $d011               ; ... or not: 6 matches no line before 78
}
m2      inc delay
        lda delay
        and #15
        sta delay
        ldx #20
-       dex
        bne -
        lda #$1b
        sta $d011
        jmp $ea81
delay   !byte 0
