; rastercmp311.asm - rastercmp.asm moved to line 311 (D011 bit 7 set, entry at $133,
; the compare written is $137): there a write in the last cycle still triggers, as line 0
; reads 311 in its first cycle. Build with -DPD=35. Original header follows.
; rastercmp.asm - when does a raster IRQ come if $D012 is set to the line the beam is
; on? (r65's README: "by the same rule as the rest but no test pins it".)
; Entry 0 (line 0, raw): an IRQ on line 0 (the VIC's line-0 compare is late by a cycle).
; Entry 1 (line $40, double IRQ): on line $44, at cycle c = frame & 63 (one cycle more
;   each frame, by a jump into a cmp slide), with interrupts enabled, $D012 := $44.
;   An IRQ that comes lands in "probe" (traced). Then $D012 := $49 and $D019 is
;   acknowledged at a cycle that sweeps (by frame / 2) over the $49 compare, I flag
;   set; after cli an IRQ comes (probe2) only if the acknowledge came first.
; tools/vice-trace.sh with the addresses of probe and probe2 compares every hit.
; -DFIX=c pins the first part to one cycle (FIX=54: the write lands in cycle 62).
NH = 1
!ifndef PD { PD = 0 }
!source "irq_base.asm"
lines   !byte $33
modes   !byte 0
hlo     !byte <h_probe
hhi     !byte >h_probe
fc = $f4

init    lda #$9b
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
        sta $d019               ; the double IRQ's own flag (line $41) away
        lda #$37
        cli
        sta $d012               ; written in cycle c of line $44
        !fill 20, $ea           ; an IRQ would come in here
        sei
        ; part 2: compare for line $46 armed, acknowledge at a sweeping cycle
        lda #<probe2
        sta $fffe
        lda #>probe2
        sta $ffff
        lda #$49
        sta $d012
        lda fc
        lsr
        and #63
        eor #63
        sta jv2+1
        ldx #30                 ; wait into line $48 (tuned with the trace)
-       dex
        bne -
jv2     jmp slide2
probe   pha                     ; IRQ from the $D012 write
        lda #1
        sta $d019
        pla
        rti

        !align 255, 0, 0
slide2  !fill 64, $c9
        !byte $c5, $ea
        lda #1
        sta $d019               ; acknowledge, swept across the $49 compare (line 73, cycle 0)
        cli
        !fill 30, $ea           ; an IRQ for line $49 comes in here if it was not acknowledged
        sei
        jmp next
probe2  pha
        lda #1
        sta $d019
        pla
        rti

        !align 255, 0, 0
h_probe inc fc
!ifdef FIX {                    ; repro: the same cycle every frame
        lda #63 - FIX
        nop
        nop
} else {
        lda fc
        and #63
        eor #63
}
        sta jv+1                ; offset 63 - c into the slide
        +delay 23 + PD
jv      jmp slide
