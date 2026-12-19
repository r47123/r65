; SID combined-waveform probe: $D41B (voice 3's waveform, upper 8 bits) read every 11
; cycles (at `probe`) through every combination of two or three waveforms, with and
; without ring modulation, and with noise (which also writes the shift register back).
; Frequency $1234: the upper 12 accumulator bits step about 12.4 per read, so 512 reads
; go through the whole table at many phases. Pulse width $9a7.
; acme -f cbm -o sidcomb.prg sidcomb.asm
        * = $0801
        !byte $0b, $08, $0a, $00, $9e, $32, $30, $36, $31, $00, $00, $00   ; 10 SYS2061
        * = $080d
start   sei
        lda #$0f
        sta $d418
        lda #$34
        sta $d40e
        lda #$12
        sta $d40f
        lda #$a7
        sta $d410
        lda #$09
        sta $d411
        lda #$21                ; voice 2 at $0321, for ring modulation
        sta $d407
        lda #$03
        sta $d408
        ldx #0
next    lda waves,x
        beq done
        sta $d412
        txa
        pha
        ldy #2
        jsr samples
        pla
        tax
        inx
        bne next
done    jmp done

samples ldx #0
s1      lda $d41b
probe   nop
        dex
        bne s1
        dey
        bne samples
        rts

waves   !byte $30, $50, $60, $70, $34, $54, $74, $20, $50, $90, $c0, $b0, $f0, $10, $30, 0
