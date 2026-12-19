; SID envelope probe: voice 3's envelope read from $D41C every 9 cycles (the
; instruction at `probe` sees it in A), through attack, decay, sustain and release,
; a gate on/off in the middle of a release, and an attack cut short.
; acme -f cbm -o sidenv.prg sidenv.asm
        * = $0801
        !byte $0b, $08, $0a, $00, $9e, $32, $30, $36, $31, $00, $00, $00   ; 10 SYS2061
        * = $080d
start   sei
        lda #$0f
        sta $d418
        lda #$22                ; attack 2, decay 2
        sta $d413
        lda #$84                ; sustain 8, release 4
        sta $d414
        lda #$21                ; sawtooth, gate on
        sta $d412
        ldy #20
        jsr sample              ; attack to $ff, decay to $88, sustain
        lda #$20                ; gate off: release
        sta $d412
        ldy #6
        jsr sample
        lda #$21                ; gate on in the middle of the release
        sta $d412
        ldy #2
        jsr sample
        lda #$20                ; and off again
        sta $d412
        ldy #40
        jsr sample              ; down to 0, where it stays
        lda #$00                ; attack 0, decay 0
        sta $d413
        lda #$21
        sta $d412
        ldy #1
        jsr sample
        lda #$20                ; cut the attack short
        sta $d412
        ldy #12
        jsr sample
done    jmp done

sample  ldx #0
s1      lda $d41c
probe   dex
        bne s1
        dey
        bne sample
        rts
