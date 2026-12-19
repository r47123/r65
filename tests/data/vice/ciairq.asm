; a CIA 1 timer interrupt started in every phase against the code that follows it
;   acme -f cbm -o ciairq.prg ciairq.asm              the code is NOPs
;   acme -DICR=1 -f cbm -o ciairq_icr.prg ciairq.asm  the code reads the ICR
; In the border (no badlines) the timer is started with latch 2..17, continuous and
; one-shot in turn; `after` is reached when the code is through, `irq` when the interrupt
; comes (KERNAL entry $FF48 first). With ICR=1 the three reads land before, in and after
; the cycle in which the line falls; what they read is in A, X and Y at `show`, what a
; fourth read after stopping the timer finds is in A at `left`.
* = $0801
!byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,$00,$00,$00
* = $080d
        sei
        lda #<irq
        sta $0314
        lda #>irq
        sta $0315
        lda #2
        sta latch
        lda #0
        sta count
round   lda #$7f
        sta $dc0d
        lda #0
        sta $dc0e
        lda latch
        sta $dc04
        lda #0
        sta $dc05
        bit $dc0d
        lda #$81
        sta $dc0d
-       lda $d011               ; wait for the lower border
        bpl -
        lda count
        and #1
        asl
        asl
        asl
        ora #$11                ; $11 continuous, $19 one-shot
        cli
        sta $dc0e
!ifdef ICR {
        lda $dc0d
        ldx $dc0d
        ldy $dc0d
        nop                     ; room for an interrupt the reads did not take away
        nop
        nop
        nop
        nop
        nop
        sei
        sty tmp
        ldy count
        sta $c000,y
        txa
        sta $c100,y
        lda tmp
        sta $c200,y
} else {
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        nop
        sei
}
after   lda #0
        sta $dc0e
!ifdef ICR {
        ldy count
        lda $c000,y
        ldx $c100,y
        ldy tmp
show    nop                     ; A, X, Y: what the three reads saw
        lda $dc0d               ; and what is left in the ICR
left    nop
}
        inc count
        lda count
        and #1
        bne round
        inc latch
        lda latch
        cmp #18
        bne round
        lda #2
        sta latch
done    jmp done

irq     lda #0                  ; stop the timer, or a short continuous one never lets go
        sta $dc0e
        bit $dc0d
        pla
        tay
        pla
        tax
        pla
        rti
latch   !byte 0
count   !byte 0
tmp     !byte 0
