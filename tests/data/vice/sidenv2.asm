; SID envelope probe 2: gate writes at every phase of the rate counter. Attack and
; release 0 step every 9 cycles; each round is 9k+r cycles long, so its gate writes
; fall one phase later than the last round's. $D41C is read every 11 cycles (at
; `probe`). Then the ADSR delay bug: the attack rate lowered below the running rate
; counter, which then counts on to $7FFF before the next step.
; acme -f cbm -o sidenv2.prg sidenv2.asm
        * = $0801
        !byte $0b, $08, $0a, $00, $9e, $32, $30, $36, $31, $00, $00, $00   ; 10 SYS2061
        * = $080d
start   sei
        lda #$0f
        sta $d418
        lda #$00                ; attack 0, decay 0
        sta $d413
        lda #$f0                ; sustain 15, release 0
        sta $d414
        lda #27
        sta rounds
round   lda #$20                ; gate off, wait for 0
        sta $d412
        ldy #4
        jsr wait
        lda #$21                ; gate on
        sta $d412
        ldx #30
        jsr sample
        lda #$20                ; cut the attack
        sta $d412
        ldx #30
        jsr sample
        dec rounds
        bne round

        lda #$f0                ; attack 15: a step every 31,251 cycles
        sta $d413
        lda #$21
        sta $d412
        ldy #9                  ; about 20,000 cycles in
        jsr wait
        lda #$00                ; attack 0, below the counter
        sta $d413
        ldy #20                 ; the counter runs on to $7fff, then steps every 9 cycles
        jsr samples
done    jmp done

wait    ldx #0                  ; y * 256 * 9 cycles
w1      dex
        nop
        nop
        bne w1
        dey
        bne wait
        rts

samples ldx #0                  ; y * 256 samples
        jsr sample
        dey
        bne samples
        rts

sample  lda $d41c               ; x samples, 11 cycles apart
probe   nop
        dex
        bne sample
        rts

rounds  !byte 0
