; CORRIDORS: a tiny puzzle for r65's explorer (acme -f cbm -o corridors.prg -l corridors.txt corridors.asm)
;
; Walk from the left square to the right one and be there with the key and the lamp. The
; floor falls behind you; only the two squares hold. The door wants the key.
; Joystick 2, one step for each push.

WALL = 0
HOLE = 1                        ; walls and holes stop you
FLOOR = 2                       ; falls when you leave it
SQUARE = 3
DOOR = 4
KEY = 5
LAMP = 6
EXIT = 7
WIDTH = 9
MAPSIZE = 63

pos = $20                       ; the cell you are in
have = $21                      ; 1 the key, 2 the lamp
won = $22
moves = $23                     ; how often you moved, for show
mv = $24                        ; 0 stay, 1 up, 2 down, 3 left, 4 right
joyold = $25
map = $0340

* = $0801
        !byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,0,0,0 ; 10 SYS2061
* = $080d
start   sei
        lda #0
        sta $d020
        sta $d021
        ldx #0
-       lda #$20
        sta $0400,x
        sta $0500,x
        sta $0600,x
        sta $0700,x
        inx
        bne -
        jsr init
        lda #$ff
        sta joyold

wait                            ; for the next frame
-       lda $d012
        cmp #250
        bne -
-       lda $d012
        cmp #250
        beq -
main_loop                       ; the CPU comes here once a frame
        jsr joystick
        jsr tick
        jsr draw
        jmp wait

joystick                        ; mv from a fresh push
        lda $dc00
        tax
        eor #$ff
        and joyold              ; pushed now and not before
        stx joyold
        ldx #1
-       lsr
        bcs +
        inx
        cpx #5
        bne -
        ldx #0
+       stx mv
        rts

init    ldx #MAPSIZE-1
-       lda level,x
        sta map,x
        dex
        bpl -
        lda #0
        sta have
        sta won
        sta moves
        lda #3*WIDTH+1
        sta pos
        rts

; ---- all the rules ----
tick    ldx mv
        beq .stay
        lda pos
        clc
        adc delta,x
        tay                     ; where to
        lda map,y
        cmp #FLOOR
        bcc .stay
        cmp #DOOR
        bne +
        lda have
        lsr
        bcc .stay               ; no key
+       ldx pos
        lda map,x
        cmp #SQUARE
        beq +
        cmp #EXIT
        beq +
        lda #HOLE
        sta map,x
+       sty pos
        inc moves
        lda map,y
        ldx #1
        cmp #KEY
        beq .take
        inx
        cmp #LAMP
        beq .take
        cmp #EXIT
        bne .stay
        lda have
        cmp #3
        bne .stay
        lda #1
        sta won
.stay   rts
.take   txa
        ora have
        sta have
        lda #FLOOR
        sta map,y
        rts

draw    ldx #0
        ldy #0
.next   lda map,x
        cpx pos
        bne +
        lda #8
+       stx .x
        tax
        lda shapes,x
.at     sta $0400+8*40+15,y
        iny
.x = * + 1
        ldx #0
        inx
        cpy #WIDTH
        bne +
        ldy #0
        lda .at+1
        clc
        adc #40
        sta .at+1
        bcc +
        inc .at+2
+       cpx #MAPSIZE
        bne .next
        lda #<($0400+8*40+15)
        sta .at+1
        lda #>($0400+8*40+15)
        sta .at+2
        lda won
        beq +
        ldx #3
-       lda text,x
        sta $0400+17*40+17,x
        dex
        bpl -
+       rts

delta   !byte 0, <-WIDTH, WIDTH, <-1, 1
shapes  !scr "# .o+kle@"
text    !scr "done"
level   !byte 0,0,0,0,0,0,0,0,0
        !byte 0,2,2,2,5,2,2,2,0
        !byte 0,2,0,0,0,0,0,2,0
        !byte 0,3,2,2,4,2,2,7,0
        !byte 0,2,0,0,0,0,0,2,0
        !byte 0,2,2,2,6,2,2,2,0
        !byte 0,0,0,0,0,0,0,0,0
