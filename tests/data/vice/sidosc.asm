; SID oscillator probe: $D41B (voice 3's waveform, upper 8 bits) read every 11 cycles
; (at `probe`) through noise, sawtooth, triangle with ring modulation, pulse, the test
; bit, hard sync and no waveform; then a write-only register ($D41D) read every 11
; cycles (at `bprobe`) after a write, to see the data bus value fade.
; acme -f cbm -o sidosc.prg sidosc.asm
        * = $0801
        !byte $0b, $08, $0a, $00, $9e, $32, $30, $36, $31, $00, $00, $00   ; 10 SYS2061
        * = $080d
start   sei
        lda #$0f
        sta $d418
        lda #$ff                ; noise at the highest frequency
        sta $d40e
        sta $d40f
        lda #$80
        sta $d412
        ldy #4
        jsr samples
        lda #$34                ; sawtooth, $1234
        sta $d40e
        lda #$12
        sta $d40f
        lda #$20
        sta $d412
        ldy #2
        jsr samples
        lda #$21                ; voice 2 at $0321 rings voice 3's triangle
        sta $d407
        lda #$03
        sta $d408
        lda #$14
        sta $d412
        ldy #2
        jsr samples
        lda #$00                ; pulse, width $800
        sta $d410
        lda #$08
        sta $d411
        lda #$40
        sta $d412
        ldy #2
        jsr samples
        lda #$88                ; noise held by the test bit
        sta $d412
        ldy #1
        jsr samples
        lda #$80                ; and released
        sta $d412
        ldy #2
        jsr samples
        lda #$22                ; sawtooth synced to voice 2
        sta $d412
        ldy #2
        jsr samples
        lda #$00                ; no waveform: the output floats
        sta $d412
        ldy #1
        jsr samples
        lda #$5a                ; the data bus after a write
        sta $d400
        ldy #40
        jsr bsamples
done    jmp done

samples ldx #0
s1      lda $d41b
probe   nop
        dex
        bne s1
        dey
        bne samples
        rts

bsamples ldx #0
b1      lda $d41d
bprobe  nop
        dex
        bne b1
        dey
        bne bsamples
        rts
