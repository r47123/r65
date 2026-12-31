; LOCK: a tiny game of timing for `explore --best` (acme -f cbm -o lock.prg -l lock.txt lock.asm)
;
; A hand runs round a dial of 16 places, one place every two frames. Fire on joystick 2 while
; it stands at the open place draws a bolt; the next one opens elsewhere. Fire anywhere else
; costs one of three tries. All three bolts: open.

hand = $20                      ; 0-15
half = $21
bolts = $22                     ; drawn so far
tries = $23
firing = $24                    ; fire was held in the frame before

* = $0801
        !byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,0,0,0 ; 10 SYS2061
* = $080d
start   sei
        lda #0
        sta hand
        sta half
        sta bolts
        sta firing
        lda #3
        sta tries

wait                            ; for the next frame
-       lda $d012
        cmp #250
        bne -
-       lda $d012
        cmp #250
        beq -
main_loop                       ; the CPU comes here once a frame
        lda half
        eor #1
        sta half
        bne +
        ldx hand
        inx
        txa
        and #15
        sta hand
+       lda $dc00
        and #$10
        beq .down
        lda #0
        sta firing
        beq show
.down   lda firing
        bne show                ; still the same press
        inc firing
        lda bolts
        cmp #3
        beq show
        lda tries
        beq show
        ldx bolts
        lda hand
        cmp places,x
        bne +
        inc bolts
        bne show
+       dec tries

show    lda hand
        sta $0400+12*40+18
        lda bolts
        ora #$30
        sta $0400+12*40+20
        lda tries
        ora #$30
        sta $0400+12*40+22
        jmp wait

places  !byte 4, 13, 7
