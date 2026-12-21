; rasteredge.asm - is the raster compare an edge (VICE's raster_irq_triggered)?
; Part 1: compare $44, matching from line $44's start and acknowledged; then $45 is
;   written at cycle c of line $44 (c = frame & 63). An IRQ for line $45 lands in probe:
;   VICE has one unless the write fell in the line's last cycle (still matching then).
; Part 2 (line $48): compare $48 matched and acknowledged, then $49 and $48 again a
;   few cycles apart: VICE sees a cycle without a match, a new edge: probe2.
NH = 2
!ifndef PD { PD = 0 }
!source "irq_base.asm"
lines   !byte $00, $40
modes   !byte 1, 0
hlo     !byte <h_zero, <h_probe
hhi     !byte >h_zero, >h_probe
fc = $f4

init    lda #$1b
        sta $d011
        lda #0
        sta fc
        rts

h_zero  inc fc
        jmp next

        !align 255, 0, 0
slide   !fill 64, $c9           ; entered at offset 63 - c: one cycle per byte
        !byte $c5, $ea
        lda #<probe
        sta $fffe
        lda #>probe
        sta $ffff
        lda #1
        sta $d019               ; line $44's match away (from c >= 10 on; before, line $43's flag)
        lda #$45
        cli
        sta $d012               ; written in cycle c of line $44
        !fill 70, $ea           ; an IRQ for line $45 comes in here
        sei
        ; part 2
        lda #<probe2
        sta $fffe
        lda #>probe2
        sta $ffff
-       lda $d012
        cmp #$48
        bne -
        lda #$48
        sta $d012               ; matches: latched
        lda #1
        sta $d019               ; acknowledged
        lda #$49
        sta $d012               ; away for a few cycles
        lda #$48
        sta $d012               ; and back: a new edge in VICE
        cli
        !fill 10, $ea
        sei
        jmp next
probe   pha
        lda #1
        sta $d019
        pla
        rti
probe2  pha
        lda #1
        sta $d019
        pla
        rti

        !align 255, 0, 0
h_probe lda #$44
        sta $d012               ; line $44 will match from its first cycle
        lda fc
        and #63
        eor #63
        sta jv+1                ; offset 63 - c into the slide
        +delay 17 + PD
jv      jmp slide
