; SID sound probe: everything that reaches the audio output, for comparing c64run --wav
; with VICE's wav sample for sample. About 3.5 s after RUN:
;   1. three voices (pulse, sawtooth, triangle), no filter
;   2. all three through the low-pass at resonance 15, cutoff swept up
;   3. band-pass, resonance 8, cutoff swept down
;   4. high-pass and notch (LP+HP), resonance 0, voice 3 off
;   5. digi: the volume register written 4,000 times, no voices
;   6. ring modulation, hard sync, noise, combined waveforms through the band-pass
;   7. release
; acme -f cbm -o sidsound.prg sidsound.asm
        * = $0801
        !byte $0b, $08, $0a, $00, $9e, $32, $30, $36, $31, $00, $00, $00   ; 10 SYS2061
        * = $080d
start   sei
        ldx #$18                ; all registers 0
        lda #0
clr     sta $d400,x
        dex
        bpl clr
        ldx #6                  ; ADSR: attack 2, decay 4, sustain 12, release 9
v       lda #$24
        sta $d405
        sta $d40c
        sta $d413
        lda #$c9
        sta $d406
        sta $d40d
        sta $d414
        dex
        bne v
        lda #$1c                ; voice 1: pulse, width $600, $1c4b
        sta $d401
        lda #$4b
        sta $d400
        lda #$06
        sta $d403
        lda #$25                ; voice 2: sawtooth, $2507
        sta $d408
        lda #$07
        sta $d407
        lda #$0e                ; voice 3: triangle, $0e18
        sta $d40f
        lda #$18
        sta $d40e
        lda #$0f
        sta $d418
        lda #$41
        sta $d404
        lda #$21
        sta $d40b
        lda #$11
        sta $d412
        ldy #0                  ; 1. no filter
        jsr wait

        lda #$f7                ; 2. low-pass, resonance 15, all voices, cutoff up
        sta $d417
        lda #$1f
        sta $d418
        ldx #0
s2      stx $d416
        txa
        sta $d415
        ldy #1
        jsr wait
        inx
        inx
        bne s2

        lda #$87                ; 3. band-pass, resonance 8, cutoff down
        sta $d417
        lda #$2f
        sta $d418
        ldx #$ff
s3      stx $d416
        ldy #1
        jsr wait
        dex
        dex
        cpx #$ff
        bne s3

        lda #$07                ; 4. high-pass, resonance 0, voice 3 off
        sta $d417
        lda #$40
        sta $d416
        lda #$cf
        sta $d418
        ldy #100
        jsr wait
        lda #$5f                ; notch (low-pass + high-pass), voice 3 back
        sta $d418
        ldy #100
        jsr wait

        lda #$00                ; 5. digi: gates off, then the volume as a 4-bit DAC
        sta $d404
        sta $d40b
        sta $d412
        sta $d417
        ldy #40
        jsr wait
        ldx #0
s5      txa
        and #$0f
        sta $d418
        lda tab,x
        sta $d418
        dex
        bne s5
        ldy #16
s5b     txa
        sta $d418
        lsr
        sta $d418
        inx
        bne s5b
        dey
        bne s5b

        lda #$0f                ; 6. ring modulation, sync, noise, combined waveforms
        sta $d418
        lda #$f7
        sta $d417
        lda #$20
        sta $d416
        lda #$2f
        sta $d418
        lda #$15                ; voice 1 triangle ringed by voice 3
        sta $d404
        lda #$23                ; voice 2 sawtooth synced to voice 1
        sta $d40b
        lda #$81                ; voice 3 noise
        sta $d412
        ldy #150
        jsr wait
        lda #$71                ; combined waveforms
        sta $d404
        lda #$61
        sta $d40b
        lda #$31
        sta $d412
        ldy #150
        jsr wait

        lda #$70                ; 7. release
        sta $d404
        lda #$60
        sta $d40b
        lda #$30
        sta $d412
        ldy #0
        jsr wait
done    jmp done

wait    txa                     ; Y * 256 * 5 cycles (Y = 0: 256), keeping X
        pha
        ldx #0
w1      dex
        bne w1
        dey
        bne w1
        pla
        tax
        rts

tab     !for i, 0, 255 { !byte (i * 7 + (i >> 3)) & 15 }
