; raster interrupts on nine lines in turn, a main loop of mixed instructions
;   acme -f cbm -o rirq.prg rirq.asm
;   acme -DSPR=1 -f cbm -o rirq_spr.prg rirq.asm              all eight sprites at Y 100
;   acme -DSPR=1 -DMASKS=1 -f cbm -o rirq_masks.prg rirq.asm  a new set of sprites every other frame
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
        sta idx
        sta $fb
        lda #$c0
        sta $fc
        ldy #0
!ifdef SPR {
        ldx #14
-       lda #100
        sta $d001,x
        txa
        asl
        asl
        asl
        adc #60
        sta $d000,x
        dex
        dex
        bpl -
        lda #$ff
        sta $d015
}
        lda #0
        sta $d012
        lda $d011
        and #$7f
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
        ldx idx
        inx
        cpx #9
        bne +
!ifdef MASKS {
        inc frame               ; a new sprite set every other frame
        lda frame
        lsr
        and #15
        tax
        lda masks,x
        sta $d015
}
        ldx #0
+       stx idx
        lda lo,x
        sta $d012
        lda $d011
        and #$7f
        ora hi,x
        sta $d011
        jmp $ea81
idx     !byte 0
frame   !byte 0
masks   !byte $01,$02,$04,$08,$10,$20,$40,$80,$11,$28,$44,$82,$0f,$f0,$55,$00
lo      !byte 0, 20, 51, 52, 100, 110, 250, <280, <311
hi      !byte 0, 0, 0, 0, 0, 0, 0, $80, $80
