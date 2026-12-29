; ============================================================================
;  W I L D W A S S E R  -  a kayak run (C64, acme)
;
;  The river scrolls towards you (vertical scroller, two screens in VIC bank 3).
;  Every river cell has a flow vector that is added to the kayak's speed.
;
;  Sprites: 0 = kayak, 1 = paddle, 2-7 = multiplexed (gate poles, driftwood,
;  spray, bottles). Collisions are the VIC's own: coll_read reads (and so clears)
;  $D01E/$D01F before a hardware sprite gets its next object, so within a zone each
;  bit stands for exactly one object. Water is drawn with the two background bit
;  pairs only, so $D01F means rock or bank.
;
;  normal:  acme -f cbm -o wildwasser.prg wildwasser.asm
;  test:    acme -DTEST=1 ...  (the title starts itself, an autopilot follows the
;           racing line through section 1 and sprints blindly into section 2)
; -DSTARTLEVEL=n starts in section n+1 (the TEST autopilot then steers that one)
; ============================================================================
!cpu 6510
!ifndef TEST { TEST = 0 }
!ifndef STARTLEVEL { STARTLEVEL = 0 }

SCRA     = $c000
SCRB     = $c400
CHARSET  = $c800
STSCR    = $e000            ; status bar screen (rows 22 and 23 are shown)
SPRMEM   = $e400            ; sprite 144 on
NG       = 4                ; gates (two poles each)
NO       = 6                ; other objects
NVS      = NG*2 + NO        ; virtual sprites 0-7 poles, 8-13 objects
STATUS_LINE = 228
BOTTOM_LINE = 250
BARROW   = STSCR + 22*40
MSGROW   = STSCR + 23*40

ST_PLAY  = 0
ST_CLEAR = 1
ST_OVER  = 2
ST_TITLE = 3

T_SPLASH = 6                ; spray at the kayak (not in the spawn lists)

SFX_PADDLE = 0
SFX_BUMP = 1
SFX_GATE = 2
SFX_BAD  = 3
SFX_CAPS = 4
SFX_ROLL = 5
SFX_TICK = 6
SFX_BOT  = 7

; ---- zero page -------------------------------------------------------------
tmp      = $02
tmp2     = $03
tmp3     = $04
ptr      = $05
sptr     = $07
sptr2    = $09
colptr   = $0b
fp       = $0d              ; flow line
rp       = $0f              ; row pointer
stp      = $11              ; next stamp
spawnptr = $13
irqjmp   = $15              ; 3: jmp handler ($FFFF stays 0: the VIC's idle byte)
qxl      = $18
qxh      = $19
qy       = $1a
frame    = $1b
frameflag= $1c
state    = $1d
level    = $1e
round    = $1f
boats    = $20
score    = $21              ; 3 bytes BCD
hiscore  = $24
rnd      = $27
joy      = $29
joyold   = $2a
firedge  = $2b
leave    = $2c
msgtimer = $2d
yscr     = $2e              ; 0-7
front    = $2f
fronthi  = $30
toprow   = $31              ; 2: map row in line 0 of the shown screen
chunk    = $33              ; parts of the back screen that are done (0-5)
dy       = $34              ; pixels scrolled this frame
sfrac    = $35
d011v    = $36
d018v    = $37
wcol     = $38
barcol   = $39
denv     = $3a
listready= $3b
nnext    = $3c
mux_k    = $3d
nshow    = $3e
imsb     = $3f
ien      = $40
itmp     = $41
itmp2    = $42
itmp3    = $43
c_ss     = $44              ; $D01E, $D01F of the last zone
c_sb     = $45
kbg      = $46              ; the kayak touched rock or bank
khit     = $47
pl_xf    = $48
pl_xl    = $49
pl_xh    = $4a
pl_y     = $4b
vxl      = $4c              ; sideways speed, 1/32 pixel, with fraction
vx       = $4d
vyl      = $4e              ; speed downstream
vy       = $4f
padx     = $50
pady     = $51
ytarget  = $52
caps     = $53              ; > 0: upside down, frames since
capslock = $54
inv      = $55
timeleft = $56              ; BCD seconds
tick     = $57
gatesok  = $58              ; BCD
kline    = $59
kx2      = $5a              ; kayak's sprite x / 2
timer    = $5b
mrow     = $5c              ; 2
rowbit   = $5e
bl       = $5f
br       = $60
si       = $61
scur     = $62
skey     = $63
nn       = $64
sfxt     = $65
sfxid    = $66
sfxprio  = $67
sfxf     = $68
sfxd     = $69
mus_on   = $6a
mus_p    = $6b              ; 2
mus_i    = $6d
mus_t    = $6e
mus_tempo= $6f
mus_loop = $70
savx     = $71
savy     = $72
pcol     = $73
tmpcol   = $74
solidbits= $75
titlet   = $76
colhi    = $77              ; high byte of the screen being drawn
leftp    = $78              ; 2
rightp   = $7a              ; 2
flowp    = $7c              ; 2
pathp    = $7e              ; 2
fin      = $80              ; 2
stype    = $82
t1       = $83
hkxl     = $84              ; kayak as shown (latched at the bottom)
hkxh     = $85
hky      = $86
hkp      = $87
hpp      = $88
hkc      = $89
hken     = $8a
nkp      = $8b
npp      = $8c
nkc      = $8d
nken     = $8e
hitlog   = $8f
stroke   = $90
krow     = $91              ; 2
fidx     = $93
penalty  = $94
bowhit   = $95
hys      = $96              ; y scroll on show

; ---- arrays (not in the PRG) ----------------------------------------------
BSS   = $be00
sxl   = BSS                 ; virtual sprites
sxh   = sxl + NVS
sy    = sxh + NVS
sp    = sy + NVS
sc    = sp + NVS
nxl   = sc + NVS            ; sorted list being built
nxm   = nxl + NVS
ny    = nxm + NVS
np    = ny + NVS
nc    = np + NVS
nid   = nc + NVS
hxl   = nid + NVS           ; list on show
hxm   = hxl + NVS
hy    = hxm + NVS
hp    = hy + NVS
hc    = hp + NVS
hid   = hc + NVS
order = hid + NVS
vhit  = order + NVS         ; +1: $D01E: object hit the kayak
vbg   = vhit + NVS + 1      ; +1: $D01F: object touches rock
hwobj = vbg + NVS + 1       ; hardware sprite -> object (NVS = none)
g_on  = hwobj + 8
g_y   = g_on + NG
g_l   = g_y + NG            ; left and right pole, sprite x / 2
g_r   = g_l + NG
g_st  = g_r + NG            ; 0 open, 1 passed, 2 spoilt
g_side= g_st + NG           ; 1 = the kayak is past it
g_tch = g_side + NG
o_t   = g_tch + NG
o_xf  = o_t + NO
o_xl  = o_xf + NO
o_xh  = o_xl + NO
o_yf  = o_xh + NO
o_y   = o_yf + NO
o_vx  = o_y + NO
o_tm  = o_vx + NO
BSS_END = o_tm + NO

; five parts of the next screen: its new top row, then 22 rows moved down by one
!macro copy_rows .src, .dst, .r0, .r1 {
  ldx #39
.l
  !for .r, .r0, .r1 {
    lda .src + .r*40, x
    sta .dst + .r*40 + 40, x
  }
  dex
  bmi .e
  jmp .l
.e
}

!macro water_row .dst {
  !for .c, 0, 9 {
    ldy #.c*2
    lda (fp),y
    tax
    lda fl_char,x
    ora rowbit
    sta .dst + .c*4
    ora #1
    sta .dst + .c*4 + 1
    iny
    lda (fp),y
    tax
    lda fl_char,x
    ora rowbit
    ora #2
    sta .dst + .c*4 + 2
    ora #1
    sta .dst + .c*4 + 3
  }
}

* = $0801
  !byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,0,0,0
* = $080d
start
  sei
  cld
  ldx #$ff
  txs
  lda #$7f
  sta $dc0d
  sta $dd0d
  lda $dc0d
  lda $dd0d
  lda #$ff
  sta $dc02
  lda #0
  sta $dc03
  lda #$7f
  sta $dc00
  ldx #$02
  lda #0
- sta $00,x
  inx
  cpx #$a0
  bne -
  ; char ROM -> RAM charset (chars 0-63), then ours
  lda #$33
  sta $01
  ldx #0
- lda $d000,x
  sta CHARSET,x
  lda $d100,x
  sta CHARSET+$100,x
  inx
  bne -
  lda #$34                  ; the charset ends below $D000, but stay in RAM
  sta $01
  ldx #0
- lda water_chars,x
  sta CHARSET+64*8,x
  lda water_chars+(water_end-water_chars-256),x
  sta CHARSET+64*8+(water_end-water_chars-256),x
  inx
  bne -
- !for i, 0, 3 {
    lda solid_chars+i*256,x
    sta CHARSET+128*8+i*256,x
  }
  inx
  bne -
  lda #$35
  sta $01
  ; sprites
  lda #<sprite_data
  sta ptr
  lda #>sprite_data
  sta ptr+1
  lda #<SPRMEM
  sta sptr
  lda #>SPRMEM
  sta sptr+1
  ldx #>(NSPRITES*64+255)
  ldy #0
- lda (ptr),y
  sta (sptr),y
  iny
  bne -
  inc ptr+1
  inc sptr+1
  dex
  bne -
  txa
- sta BSS,x
  sta BSS+$100,x
  inx
  bne -
  ldx #NVS-1
- txa
  sta order,x
  lda #$ff
  sta sy,x
  dex
  bpl -
  ; status screen: empty, all sprite pointers on the blank sprite
  ldx #79
  lda #32
- sta BARROW,x
  dex
  bpl -
  ldx #7
  lda #SPR_BLANK
- sta STSCR+$3f8,x
  dex
  bpl -
  lda $dd00
  and #$fc
  sta $dd00
  lda #0
  sta $d020
  sta $d021
  sta $d017
  sta $d01d
  sta $d01b
  sta $d015
  sta $d025
  lda #$ff
  sta $d01c
  lda #1
  sta $d026
  lda #$e1
  sta rnd
  lda #$ac
  sta rnd+1
  jsr sid_init
  ; IRQ: $FFFE -> zero page -> handler
  lda #$4c
  sta irqjmp
  lda #<irq_bottom
  sta irqjmp+1
  lda #>irq_bottom
  sta irqjmp+2
  lda #irqjmp
  sta $fffe
  lda #0
  sta $ffff
  lda #<nmi
  sta $fffa
  lda #>nmi
  sta $fffb
  lda #BOTTOM_LINE
  sta $d012
  lda #0
  sta $d011
  lda #1
  sta $d01a
  lda #$ff
  sta $d019
  cli

; ============================================================================
!zone title
title
  lda #ST_TITLE
  sta state
  lda #0
  sta level
  sta round
  jsr level_setup
  ldx #0
- lda title_texts,x
  ldy title_texts+1,x
  beq +
  stx savx
  jsr print_both
  ldx savx
  inx
  inx
  bne -
+ ldx #0
  ldy #0
- lda hiscore,x
  jsr bcd_digits
  sta rekord+3+7,y
  lda tmp
  sta rekord+3+8,y
  iny
  iny
  inx
  cpx #3
  bne -
  lda #<rekord
  ldy #>rekord
  jsr print_both
  ldx #39
- lda bar_title,x
  sta BARROW,x
  lda #32
  sta MSGROW,x
  dex
  bpl -
  lda #0
  sta titlet
  sta firedge
  lda #172
  sta pl_y
  lda #<172
  sta pl_xl
  lda #0
  sta pl_xh
  lda #7
  sta yscr
  jsr set_regs
  lda #<song_tal
  ldy #>song_tal
  ldx #9
  jsr music_start
  lda #$10
  sta denv
.loop
  jsr wait_frame
  jsr set_regs
  jsr read_joy
  inc titlet
  jsr rand
  jsr kayak_look
  jsr animate_water
  jsr sound_tick
  jsr mux_sort
!if TEST {
  lda titlet
  cmp #100
  beq .go
}
  lda firedge
  beq .loop
.go
  lda #0
  sta firedge

; ============================================================================
!zone game
new_game
  lda #0
  sta score
  sta score+1
  sta score+2
  sta round
  sta leave
  lda #STARTLEVEL
  sta level
  lda #3
  sta boats
  jsr start_level
.loop
  jsr wait_frame
  jsr read_joy
!if TEST {
  jsr autopilot
}
  jsr take_hits             ; first: the zones of the next frame are written over it
  lda state
  bne +
  jsr clock_tick
+ jsr kayak_update
  jsr scroll_step
  jsr gates_update
  jsr objects_update
  jsr kayak_look
  lda state
  cmp #ST_CLEAR
  bne +
  jsr clear_tick
+ lda state
  cmp #ST_OVER
  bne +
  dec timer
  bne +
  inc leave
+ jsr animate_water
  jsr sound_tick
  jsr msg_tick
  jsr hud_draw
  jsr mux_sort
frame_done
  lda leave
  beq .loop
  ldx #0                    ; new record?
- lda score,x
  cmp hiscore,x
  bcc .no
  bne .yes
  inx
  cpx #3
  bne -
  beq .no
.yes
  ldx #2
- lda score,x
  sta hiscore,x
  dex
  bpl -
.no
  jmp title

; ---------------------------------------------------------------------------
!zone start_level
start_level
  jsr level_setup
  lda #ST_PLAY
  sta state
  ldx level
  lda lv_time,x
  sta timeleft
  lda round                 ; every further round: 6 seconds less
  beq +
  tay
  sed
- lda timeleft
  sec
  sbc #6
  cmp #$40
  bcc .min
  sta timeleft
.min
  dey
  bne -
  cld
+ lda #50
  sta tick
  lda #0
  sta gatesok
  sta penalty
  ldx #39
- lda bar_text,x
  sta BARROW,x
  dex
  bpl -
  jsr boat_on_line
  ldx level
  lda lv_namelo,x
  ldy lv_namehi,x
  jsr msg_show
  ldx level
  lda lv_songlo,x
  ldy lv_songhi,x
  pha
  lda lv_tempo,x
  tax
  pla
  jsr music_start
  jsr hud_draw
  lda #$10
  sta denv
  rts

; the kayak upright on the racing line, safe for a while
boat_on_line
  lda #0
  sta vxl
  sta vyl
  sta vx
  sta pl_xf
  sta caps
  sta capslock
  sta kbg
  lda #20
  sta vy
  lda #110
  sta inv
  lda #168
  sta pl_y
  sta ytarget
  jsr kayak_row
  jsr path_at
  asl
  sta pl_xl
  lda #0
  rol
  sta pl_xh
  rts

; krow = map row under the kayak
kayak_row
  lda pl_y
  clc
  adc #10
row_of_line                 ; A = raster line
  sec
  sbc #48
  sec
  sbc yscr
  lsr
  lsr
  lsr
  sta tmp
  lda toprow
  sec
  sbc tmp
  sta krow
  lda toprow+1
  sbc #0
  sta krow+1
  rts

; A = racing line (sprite x / 2) at krow
path_at
  lda krow+1
  lsr
  lda krow
  ror
  lsr
  tay
  lda (pathp),y
  rts

; ---------------------------------------------------------------------------
level_setup
  lda #0
  sta denv                  ; picture off while the first screen is built
  sta msgtimer
  jsr wait_frame
  jsr set_regs
  ldx #NG-1
  lda #0
- sta g_on,x
  dex
  bpl -
  ldx #NO-1
- sta o_t,x
  dex
  bpl -
  ldx #NVS
- sta vhit,x
  sta vbg,x
  dex
  bpl -
  ldx #NVS-1
  lda #$ff
- sta sy,x
  dex
  bpl -
  ldx level
  lda lv_leftlo,x
  sta leftp
  lda lv_lefthi,x
  sta leftp+1
  lda lv_rightlo,x
  sta rightp
  lda lv_righthi,x
  sta rightp+1
  lda lv_flowlo,x
  sta flowp
  lda lv_flowhi,x
  sta flowp+1
  lda lv_pathlo,x
  sta pathp
  lda lv_pathhi,x
  sta pathp+1
  lda lv_stampslo,x
  sta stp
  lda lv_stampshi,x
  sta stp+1
  lda lv_spawnlo,x
  sta spawnptr
  lda lv_spawnhi,x
  sta spawnptr+1
  lda lv_finlo,x
  sta fin
  lda lv_finhi,x
  sta fin+1
  lda lv_c0,x
  sta wcol
  lda lv_c1,x
  sta $d022
  lda lv_c2,x
  sta $d023
  lda lv_bar,x
  sta barcol
  lda lv_c3,x
  ldx #0
- sta $d800,x
  sta $d900,x
  sta $da00,x
  sta $dae8-80,x
  inx
  bne -
  ldx level
  lda msgcols,x
  ldx #39
- sta $d800+23*40,x
  dex
  bpl -
  lda #$ff
  sta toprow
  sta toprow+1
  lda #0
  sta chunk
  sta yscr
  sta sfrac
  sta dy
  sta mus_on
  ldx #23
- stx savy
  jsr finish_screen
  jsr flip
  ldx savy
  dex
  bne -
  jmp set_regs

; ============================================================================
; the scroller: dy pixels down; the other screen is built in five parts on the way
!zone scroll
scroll_step
  lda #0
  sta dy
  lda vy                    ; vy/32 pixels
  asl
  asl
  asl
  clc
  adc sfrac
  sta sfrac
  php
  lda vy
  lsr
  lsr
  lsr
  lsr
  lsr
  plp
  adc #0
  sta dy
  clc
  adc yscr
  cmp #8
  bcc .same
  and #7
  sta yscr
  jsr finish_screen
  jsr flip
  jsr spawn_check
  lda #0
  sta t1
  beq .ahead
.same
  sta yscr
  tax
  lda need,x
  sta t1
  ; at speed work ahead, so that no frame has more than two parts to build
.ahead
  ldx dy
  clc
  lda chunk
  adc ahead,x
  cmp #5
  bcc +
  lda #5
+ cmp t1
  bcs +
  lda t1
+
  sta t1
- lda chunk
  cmp t1
  bcs .regs
  jsr build_part
  jmp -
.regs
set_regs
  lda yscr
  ora denv
  sta d011v
  ldx front
  lda d018tab,x
  sta d018v
  lda fronthi_tab,x
  sta fronthi
  rts

need  !byte 0, 1, 1, 2, 3, 3, 4, 5
ahead !byte 0, 0, 1, 2, 2

finish_screen
- lda chunk
  cmp #5
  bcs +
  jsr build_part
  jmp -
+ rts

flip
  lda front
  eor #1
  sta front
  lda #0
  sta chunk
  inc toprow
  bne +
  inc toprow+1
+ rts

build_part
  lda chunk
  inc chunk
  asl
  ldx front
  beq +
  clc
  adc #10
+ tax
  lda part_tab+1,x
  pha
  lda part_tab,x
  pha
  rts
part_tab
  !word new_rowB-1, cAB1-1, cAB2-1, cAB3-1, cAB4-1
  !word new_rowA-1, cBA1-1, cBA2-1, cBA3-1, cBA4-1

cAB1 +copy_rows SCRA, SCRB, 0, 5
  rts
cAB2 +copy_rows SCRA, SCRB, 6, 11
  rts
cAB3 +copy_rows SCRA, SCRB, 12, 16
  rts
cAB4 +copy_rows SCRA, SCRB, 17, 21
  rts
cBA1 +copy_rows SCRB, SCRA, 0, 5
  rts
cBA2 +copy_rows SCRB, SCRA, 6, 11
  rts
cBA3 +copy_rows SCRB, SCRA, 12, 16
  rts
cBA4 +copy_rows SCRB, SCRA, 17, 21
  rts

; row 0 of the back screen = map row toprow + 1
new_rowA
  jsr row_ptrs
  +water_row SCRA
  lda #>SCRA
  sta colhi
  jmp banks
new_rowB
  jsr row_ptrs
  +water_row SCRB
  lda #>SCRB
  sta colhi
  jmp banks

row_ptrs
  lda toprow
  clc
  adc #1
  sta mrow
  lda toprow+1
  adc #0
  sta mrow+1
  lda mrow
  and #1
  eor #1                    ; upper half of the pattern in odd rows
  asl
  asl
  sta rowbit
  lda mrow+1
  lsr
  lda mrow
  ror
  lsr
  tax
  lda mul20lo,x
  clc
  adc flowp
  sta fp
  lda mul20hi,x
  adc flowp+1
  sta fp+1
  lda leftp
  sta rp
  lda leftp+1
  clc
  adc mrow+1
  sta rp+1
  ldy mrow
  lda (rp),y
  sta bl
  lda rightp
  sta rp
  lda rightp+1
  clc
  adc mrow+1
  sta rp+1
  lda (rp),y
  sta br
  rts

!zone banks
banks
  lda mrow                  ; grass texture, 4 different rows
  and #3
  tax
  lda grasslo,x
  sta ptr
  lda grasshi,x
  sta ptr+1
  lda #0
  sta sptr
  lda colhi
  sta sptr+1
  ; left bank: columns 0 .. l-1
  lda bl
  and #$3f
  tay
  lda bl
  asl
  rol
  rol
  and #3
  beq .lplain
  clc
  adc #C_EDGE
  sta (sptr),y              ; slope in the first water column
  dey
  jmp .lgrass
.lplain
  dey
  lda #C_EDGE
  sta (sptr),y
  dey
.lgrass
- lda (ptr),y
  sta (sptr),y
  dey
  bpl -
  ; right bank: columns r .. 39
  lda br
  and #$3f
  tay
  lda br
  asl
  rol
  rol
  and #3
  beq .rplain
  clc
  adc #C_EDGE+3
  dey
  sta (sptr),y
  iny
  bne .rgrass
.rplain
  lda #C_EDGE+3
  sta (sptr),y
  iny
.rgrass
- cpy #40
  bcs .stamps
  lda (ptr),y
  sta (sptr),y
  iny
  bne -
; rocks, trees, finish line
.stamps
  ldy #0
  lda (stp),y
  cmp mrow
  bne .done
  iny
  lda (stp),y
  sta sptr
  iny
  lda (stp),y
  sta tmp
  iny
  lda (stp),y
  beq .done                 ; end of the list
  sta tmp2
  ldy #0
  and #$7f
  sta tmp3
- lda tmp
  sta (sptr),y
  bit tmp2
  bmi +
  inc tmp
+ iny
  cpy tmp3
  bne -
  lda stp
  clc
  adc #4
  sta stp
  bcc .stamps
  inc stp+1
  bcs .stamps
.done
  rts

; ---------------------------------------------------------------------------
; spawns whose row has just appeared (still under the top border)
!zone spawn
spawn_check
  ldy #1
  lda (spawnptr),y
  cmp toprow+1
  bcc .now
  bne .none
  dey
  lda (spawnptr),y
  cmp toprow
  beq .now
  bcs .none
.now
  ldy #2
  lda (spawnptr),y
  sta stype
  iny
  lda (spawnptr),y
  sta tmp                   ; x / 2
  iny
  lda (spawnptr),y
  sta tmp2
  lda stype
  cmp #T_LOG
  bcs .object
  ldx #NG-1
- lda g_on,x
  beq +
  dex
  bpl -
  bmi .next
+ lda stype
  sta g_on,x
  lda tmp
  sec
  sbc tmp2
  sta g_l,x
  lda tmp
  clc
  adc tmp2
  sta g_r,x
  lda yscr
  clc
  adc #30
  sta g_y,x
  lda #0
  sta g_st,x
  sta g_side,x
  sta g_tch,x
  txa
  asl
  tay
  lda #0
  sta vhit,y
  sta vhit+1,y
  beq .next
.object
  jsr new_object
.next
  lda spawnptr
  clc
  adc #5
  sta spawnptr
  bcc spawn_check
  inc spawnptr+1
  bcs spawn_check
.none
  rts

; stype, tmp = x / 2, tmp2 = variant; C set = no room
new_object
  ldx #NO-1
- lda o_t,x
  beq +
  dex
  bpl -
  sec
  rts
+ lda stype
  sta o_t,x
  lda tmp
  asl
  sta o_xl,x
  lda #0
  sta o_xf,x
  sta o_yf,x
  sta o_tm,x
  sta vhit+NG*2,x
  sta vbg+NG*2,x
  rol
  sta o_xh,x
  lda yscr
  clc
  adc #30
  sta o_y,x
  jsr rand
  and #15
  ldy tmp2
  beq +
  eor #$ff
+ sta o_vx,x
  clc
  rts

; ============================================================================
; $D01E: which objects did the kayak meet?  (vhit is filled by coll_read)
!zone hits
take_hits
  lda #0
  sta hitlog
  lda state
  beq +
  jmp .drop
+ ldx #NG*2-1
.poles
  lda vhit,x
  beq .nextpole
  txa
  lsr
  tay
  lda sy,x
  jsr near
  bcs .nextpole
  lda g_tch,y
  bne .nextpole
  lda inv
  bne .nextpole
  lda #1
  sta g_tch,y
  lda #2
  jsr add_penalty
  stx savx
  lda #<msg_pole
  ldy #>msg_pole
  jsr msg_show
  ldx savx
  lda #SFX_BAD
  jsr play_sfx
.nextpole
  dex
  bpl .poles
  ldx #NO-1
.objs
  lda vhit+NG*2,x
  beq .nextobj
  lda o_y,x
  jsr near
  bcs .nextobj
  lda o_t,x
  cmp #T_LOG
  bne +
  lda inv
  ora caps
  bne .nextobj
  inc hitlog
  bne .nextobj
+ cmp #T_BOTTLE
  bne .nextobj
  lda #0
  sta o_t,x
  stx savx
  sed
  lda timeleft
  clc
  adc #5
  bcc +
  lda #$99
+ sta timeleft
  cld
  lda #$00
  ldx #$02
  jsr add_score
  lda #<msg_bottle
  ldy #>msg_bottle
  jsr msg_show
  lda #SFX_BOT
  jsr play_sfx
  ldx savx
.nextobj
  dex
  bpl .objs
  lda hitlog
  beq .drop
  jsr capsize
.drop
  ldx #NVS
  lda #0
- sta vhit,x
  dex
  bpl -
  rts

; C clear if sprite y in A overlaps the kayak's lines
near
  sec
  sbc pl_y
  bcs +
  eor #$ff
  clc
  adc #1
+ cmp #23
  rts

capsize
  lda inv
  ora caps
  bne +
  lda #1
  sta caps
  lda #0
  sta capslock
  sta firedge
  lda #<msg_caps
  ldy #>msg_caps
  jsr msg_show
  lda #SFX_CAPS
  jsr play_sfx
  jsr splash_here
+ rts

splash_here
  lda #T_SPLASH
  sta stype
  lda pl_xh
  lsr
  lda pl_xl
  ror
  sta tmp
  lda #0
  sta tmp2
  jsr new_object
  bcs +
  lda pl_y
  sta o_y,x
+ rts

; seconds of penalty in A (0-9), taken off by clock_tick; keeps X and Y
add_penalty
  clc
  adc penalty
  sta penalty
  rts

; ---------------------------------------------------------------------------
!zone clock
clock_tick
  dec tick
  beq .second
  lda penalty
  beq .out
  lda tick
  and #7
  bne .out
  dec penalty
  jmp .minus
.second
  lda #50
  sta tick
.minus
  lda timeleft
  beq .zero
  sed
  sec
  sbc #1
  cld
  sta timeleft
  beq .zero
  cmp #$10
  bcs .out
  lda #SFX_TICK
  jmp play_sfx
.zero
  lda #<msg_time
  ldy #>msg_time
game_over
  jsr msg_show
  lda #ST_OVER
  sta state
  lda #200
  sta timer
  lda #<jingle_over
  ldy #>jingle_over
  ldx #12
  jmp music_jingle
.out
  rts

; ============================================================================
!zone kayak
; paddling, current, banks and rocks, the roll
kayak_update
  lda inv
  beq +
  dec inv
+ lda #0
  sta padx
  sta pady
  lda #168
  sta ytarget
  lda state
  beq .steer
  cmp #ST_CLEAR
  bne +
  lda #<(-30)               ; behind the finish: let it run out
  sta pady
+ jmp .flow
.steer
  lda caps
  beq .paddle
  jmp .rolling
.paddle
  lda joy
  lsr
  bcc +
  ldx #36                   ; sprint
  stx pady
  ldx #126
  stx ytarget
+ lsr
  bcc +
  ldx #<(-40)               ; back-paddle
  stx pady
  ldx #198
  stx ytarget
+ lsr
  bcc +
  ldx #<(-46)
  stx padx
+ lsr
  bcc +
  ldx #46
  stx padx
+ jmp .flow

; upside down: fire in one of the two windows brings the boat up again
.rolling
  inc caps
  lda firedge
  beq .noroll
  lda #0
  sta firedge
  jsr roll_window
  bcc .early
  lda capslock
  bne .noroll
  lda #0
  sta caps
  lda #70
  sta inv
  lda #$50
  ldx #0
  jsr add_score
  lda #<msg_roll
  ldy #>msg_roll
  jsr msg_show
  lda #SFX_ROLL
  jsr play_sfx
  jsr splash_here
  jmp .flow
.early                      ; a press at the wrong moment spoils the next window
  lda caps
  cmp #58
  bcs .noroll
  lda #1
  sta capslock
.noroll
  lda caps
  cmp #36
  bne +
  lda #0
  sta capslock
+ cmp #84
  bcc .flow
  dec boats
  bne .again
  lda #0
  sta inv
  lda #<msg_over
  ldy #>msg_over
  jsr game_over
  jmp .flow
.again
  jsr boat_on_line
  lda #<msg_lost
  ldy #>msg_lost
  jsr msg_show

.flow
  lda pl_xl
  sta qxl
  lda pl_xh
  sta qxh
  lda pl_y
  clc
  adc #10
  jsr flow_at               ; X = flow vector
  stx fidx
  ; sideways: v += (current + paddle - v) / 8
  lda fl_fx,x
  clc
  adc padx
  sec
  sbc vx
  ldy #3
  jsr shifted
  lda vxl
  clc
  adc tmp
  sta vxl
  lda vx
  adc tmp2
  sta vx
  ; downstream: slower to change, / 16
  ldx fidx
  lda fl_fy,x
  clc
  adc pady
  cmp #<(-16)               ; not below -16 (the sum is -54 .. 100)
  bcs .okdown
  cmp #$80
  bcc .okdown
  lda #<(-16)
.okdown
  sec
  sbc vy
  ldy #4
  jsr shifted
  lda vyl
  clc
  adc tmp
  sta vyl
  lda vy
  adc tmp2
  bpl +
  lda #0
  sta vyl
+ sta vy
  jsr rocks
  ; x += vx / 32
  lda vx
  asl
  asl
  asl
  clc
  adc pl_xf
  sta pl_xf
  php
  lda vx
  ldy #5
- cmp #$80
  ror
  dey
  bne -
  tax                       ; -4 .. 3
  ldy #0
  cpx #$80
  bcc +
  dey
+ plp
  txa
  adc pl_xl
  sta pl_xl
  tya
  adc pl_xh
  sta pl_xh
  ; y towards its target, one pixel a frame (upside down: stay)
  lda pl_y
  cmp ytarget
  beq .ydone
  bcs .up
  inc pl_y
  bne .ydone
.up
  lda bowhit                ; not into a rock
  bne .ydone
  dec pl_y
.ydone
  lda #0
  sta kbg
  sta bowhit
  ; positions the others need
  lda pl_y
  clc
  adc #10
  sta kline
  lda pl_xh
  lsr
  lda pl_xl
  ror
  sta kx2
  lda state
  bne +
  jsr kayak_row
  lda krow
  cmp fin
  lda krow+1
  sbc fin+1
  bcc +
  lda caps
  bne +
  jmp level_clear
+ rts

; signed A * 256 >> Y -> tmp (low), tmp2 (high)
shifted
  sta tmp2
  lda #0
  sta tmp
- lda tmp2
  cmp #$80
  ror tmp2
  ror tmp
  dey
  bne -
  rts

; C set in the windows 14-31 and 46-63 of a capsize
roll_window
  lda caps
  cmp #46
  bcc +
  sbc #32
+ cmp #14
  bcc .no
  cmp #32
  bcs .no
  sec
  rts
.no
  clc
  rts

; $D01F said the kayak overlaps rock or bank: where? push it off, brake it, or tip it
rocks
  lda kbg
  bne +
  rts
+ lda #0
  sta solidbits
  ldx #4
.probe
  stx savx
  lda pl_y
  clc
  adc probey,x
  sta qy
  lda pl_xl
  clc
  adc probex,x
  sta qxl
  lda pl_xh
  adc #0
  sta qxh
  jsr solid_at              ; C = solid
  rol solidbits
  ldx savx
  dex
  bpl .probe
  ; bits: 0 = left, 1 = left bow, 2 = right, 3 = right bow, 4 = bow (x = 4 first)
  lda solidbits
  bne +
  rts
+ and #$10
  bne .front
  lda solidbits
  and #3
  beq .right
  lda solidbits
  and #$0c
  bne +                     ; rock under the whole boat: it slides over
  jsr push_right
  jmp .scrape
.right
  jsr push_left
.scrape
  lda vy                    ; a bank at sprint speed tips the boat, else it only brakes
  cmp #72
  bcc +
  jsr capsize
+ lda vy
  lsr
  lsr
  lsr
  sta tmp
  lda vy
  sec
  sbc tmp
  sta vy
  lda sfxt
  bne +
  lda #SFX_BUMP
  jsr play_sfx
+ rts
.front
  inc bowhit
  lda vy
  cmp #44
  bcc .soft
  jsr capsize
.soft
  lda #0
  sta vy
  sta vyl
  lda #SFX_BUMP
  jsr play_sfx
  lda solidbits
  and #3
  sta tmp
  lda solidbits
  and #$0c
  beq .frontl
  lda tmp
  beq push_left
  ; both sides: towards the racing line
  jsr kayak_row
  jsr path_at
  sta tmp
  lda pl_xh
  lsr
  lda pl_xl
  ror
  cmp tmp
  bcs push_left
  bcc push_right
.frontl
  lda tmp
  bne push_right
  jsr kayak_row
  jsr path_at
  sta tmp
  lda pl_xh
  lsr
  lda pl_xl
  ror
  cmp tmp
  bcc push_right
push_left
  lda #<(-40)
  sta vx
  lda pl_xl
  sec
  sbc #1
  sta pl_xl
  bcs +
  dec pl_xh
+ rts
push_right
  lda #40
  sta vx
  inc pl_xl
  bne +
  inc pl_xh
+ rts

; from the left side to the bow
probex !byte 6, 8, 18, 16, 12
probey !byte 12, 4, 12, 4, 0

; is the char under sprite position qx, line qy solid?  C = yes
solid_at
  lda qy
  sec
  sbc #48
  sec
  sbc yscr
  lsr
  lsr
  lsr
  tax
  lda qxl
  sec
  sbc #24
  sta tmp
  lda qxh
  sbc #0
  lsr
  lda tmp
  ror
  lsr
  lsr
  clc
  adc rowlo,x
  sta sptr
  lda rowhi,x
  adc fronthi
  sta sptr+1
  ldy #0
  lda (sptr),y
  asl
  rts

; flow vector number at sprite x qx (+12), raster line A -> X
flow_at
  jsr row_of_line
  lda krow+1
  lsr
  lda krow
  ror
  lsr
  tax
  lda mul20lo,x
  clc
  adc flowp
  sta fp
  lda mul20hi,x
  adc flowp+1
  sta fp+1
  lda qxl
  sec
  sbc #12
  sta tmp
  lda qxh
  sbc #0
  lsr
  lda tmp
  ror
  lsr
  lsr
  lsr
  tay
  lda (fp),y
  tax
  rts

; ---------------------------------------------------------------------------
!zone look
kayak_look
  lda #2
  sta nkc
  lda #$03
  sta nken
  lda caps
  beq .upright
  and #8
  lsr
  lsr
  lsr
  clc
  adc #SPR_HULL_A
  sta nkp
  lda #1
  sta nken                  ; the paddle is under water
  jsr roll_window
  bcc +
  lda capslock
  bne +
  lda #7                    ; now!
  sta nkc
+ rts
.upright
  lda state
  cmp #ST_TITLE
  bne +
  lda titlet
  lsr
  lsr
  lsr
  lsr
  jmp .alternate
+ ldx #SPR_BOAT
  lda vx
  bmi .l
  cmp #12
  bcc .set
  ldx #SPR_BOAT_R
  bne .set
.l
  cmp #<(-12)
  bcs .set
  ldx #SPR_BOAT_L
.set
  stx nkp
  ldx #SPR_PAD
  inc stroke
  lda padx
  ora pady
  beq .pad
  lda stroke
  and #8
  beq .pad
  lda padx
  bmi .padr
  bne .padl
  lda stroke
  lsr
  lsr
  lsr
  lsr
  bcc .padr
.padl
  ldx #SPR_PAD_L
  bne .pad
.padr
  ldx #SPR_PAD_R
.pad
  stx npp
  lda state
  cmp #ST_OVER
  bne +
  lda boats
  bne +
  sta nken
+ lda inv                   ; blink while safe
  and #4
  beq +
  lda #10
  sta nkc
+ rts
.alternate
  ldx #SPR_BOAT
  stx nkp
  and #3
  tax
  lda titlepad,x
  sta npp
  rts
titlepad !byte SPR_PAD, SPR_PAD_L, SPR_PAD, SPR_PAD_R

; ---------------------------------------------------------------------------
!zone gates
gates_update
  ldx #NG-1
.next
  lda g_on,x
  bne +
  jmp .hide
+ lda g_y,x
  clc
  adc dy
  sta g_y,x
  cmp #STATUS_LINE
  bcc .here
  ; gone: an open gate costs seconds
  lda #0
  sta g_on,x
  lda state
  ora g_st,x
  bne .hide
  stx savx
  lda #3
  jsr add_penalty
  lda #<msg_miss
  ldy #>msg_miss
  jsr msg_show
  lda #SFX_BAD
  jsr play_sfx
  ldx savx
.hide
  txa
  asl
  tay
  lda #$ff
  sta sy,y
  sta sy+1,y
  jmp .step
.here
  clc
  adc #18                   ; the foot of the poles
  cmp kline
  lda #0
  rol
  cmp g_side,x
  beq .draw
  sta g_side,x
  tay
  lda g_st,x
  ora state
  bne .draw
  lda kx2
  cmp g_l,x
  bcc .draw
  cmp g_r,x
  bcs .draw
  stx savx
  ; between the poles: Y = 1 downstream, 0 back upstream
  lda g_on,x
  cmp #T_RED
  beq .red
  cpy #1
  bne .draw
  ldx #$01
  bne .good
.red
  cpy #0
  bne .wrong
  ldx #$05
.good
  lda #0
  jsr add_score
  sed
  lda gatesok
  clc
  adc #1
  sta gatesok
  cld
  lda #SFX_GATE
  jsr play_sfx
  ldx savx
  lda #1
  sta g_st,x
  lda g_on,x
  cmp #T_RED
  bne .draw
  lda #<msg_red
  ldy #>msg_red
  jsr msg_show
  ldx savx
  jmp .draw
.wrong                      ; a red gate counts only upstream; you can still turn
  lda #<msg_wrong
  ldy #>msg_wrong
  jsr msg_show
  lda #SFX_BAD
  jsr play_sfx
  ldx savx
.draw
  txa
  asl
  tay
  lda g_y,x
  sta sy,y
  sta sy+1,y
  lda #0
  sta sxh,y
  sta sxh+1,y
  lda g_l,x
  asl
  sta sxl,y
  lda sxh,y
  rol
  sta sxh,y
  lda g_r,x
  asl
  sta sxl+1,y
  lda #0
  rol
  sta sxh+1,y
  lda #SPR_POLE
  sta sp,y
  sta sp+1,y
  lda g_st,x
  bne .done
  lda g_on,x
  cmp #T_RED
  beq +
  lda #5
  !byte $2c
+ lda #2
  !byte $2c
.done
  lda #15
  sta sc,y
  sta sc+1,y
.step
  dex
  bmi +
  jmp .next
+ rts

; ---------------------------------------------------------------------------
!zone objects
objects_update
  ldx #NO-1
.next
  lda o_t,x
  bne +
  lda #$ff
  sta sy+NG*2,x
  jmp .step
+ lda o_y,x
  clc
  adc dy
  sta o_y,x
  inc o_tm,x
  lda o_t,x
  cmp #T_LOG
  beq .log
  cmp #T_SPLASH
  beq .splash
  cmp #T_BOTTLE
  beq .bottle
  lda o_tm,x                ; spray behind a rock
  lsr
  lsr
  and #3
  tay
  lda sprayseq,y
  ldy #1
  jmp .show
.splash
  lda o_tm,x
  cmp #18
  bcs .free
  lsr
  lsr
  lsr
  clc
  adc #SPR_SPRAY_A
  ldy #1
  jmp .show
.bottle
  lda #SPR_BOTTLE
  ldy #13
  jmp .show
.free
  lda #0
  sta o_t,x
  lda #$ff
  sta sy+NG*2,x
  jmp .step

; driftwood goes with the current too, at half its speed, and turns at rocks
.log
  lda o_y,x
  cmp #50
  bcc .still
  stx savx
  lda o_xl,x
  sta qxl
  lda o_xh,x
  sta qxh
  lda o_y,x
  clc
  adc #10
  jsr flow_at
  ldy savx
  lda fl_fy,x
  bmi +
  asl
  asl                       ; / 64 pixel
  sta tmp
  lda o_yf,y
  sec
  sbc tmp
  sta o_yf,y
  lda o_y,y
  sbc #0
  sta o_y,y
+ lda vbg+NG*2,y
  beq +
  lda #0
  sta vbg+NG*2,y
  lda o_vx,y
  eor #$ff
  sta o_vx,y
+ ldx savx
  lda o_vx,x                ; + own drift, 1/32 pixel
  asl
  asl
  asl
  clc
  adc o_xf,x
  sta o_xf,x
  lda o_vx,x
  bmi .left
  lda o_xl,x
  adc #0
  sta o_xl,x
  lda o_xh,x
  adc #0
  sta o_xh,x
  jmp .still
.left
  lda o_xl,x
  adc #$ff
  sta o_xl,x
  lda o_xh,x
  adc #$ff
  sta o_xh,x
.still
  lda o_y,x
  cmp #26
  bcs +
  jmp .free
+ txa
  and #1
  clc
  adc #SPR_LOG_A
  ldy #9
.show
  sta sp+NG*2,x
  tya
  sta sc+NG*2,x
  lda o_xl,x
  sta sxl+NG*2,x
  lda o_xh,x
  sta sxh+NG*2,x
  lda o_y,x
  sta sy+NG*2,x
  cmp #STATUS_LINE
  bcc .step
  jmp .free
.step
  dex
  bmi +
  jmp .next
+ rts
sprayseq !byte SPR_SPRAY_A, SPR_SPRAY_B, SPR_SPRAY_C, SPR_SPRAY_B

; ---------------------------------------------------------------------------
!zone clear
level_clear
  lda #ST_CLEAR
  sta state
  lda #70
  sta timer
  lda #0
  sta penalty
  lda #<msg_clear
  ldy #>msg_clear
  jsr msg_show
  lda #<jingle_clear
  ldy #>jingle_clear
  ldx #7
  jmp music_jingle

clear_tick
  lda frame
  and #1
  bne .out
  lda timeleft
  beq .wait
  sed
  sec
  sbc #1
  cld
  sta timeleft
  lda #$20
  ldx #0
  jsr add_score
  lda timeleft
  and #3
  bne .out
  lda #SFX_TICK
  jmp play_sfx
.wait
  dec timer
  bne .out
  inc level
  lda level
  cmp #NLEVELS
  bcc +
  lda #0
  sta level
  inc round
+ jmp start_level
.out
  rts

; ============================================================================
; sprites: sort the 14 objects by y, hand the list to the interrupt
!zone mux
mux_sort
  lda #1
  sta si
.o
  ldx si
  cpx #NVS
  beq .done
  lda order,x
  sta scur
  tay
  lda sy,y
  sta skey
.i
  cpx #0
  beq .put
  ldy order-1,x
  lda sy,y
  cmp skey
  bcc .put
  beq .put
  tya
  sta order,x
  dex
  jmp .i
.put
  lda scur
  sta order,x
  inc si
  jmp .o
.done
  lda #0
  sta listready
  ldx #0
- ldy order,x
  lda sy,y
  cmp #$ff
  beq .end
  sta ny,x
  lda sxl,y
  sta nxl,x
  lda sxh,y
  sta nxm,x
  lda sp,y
  sta np,x
  lda sc,y
  sta nc,x
  tya
  sta nid,x
  inx
  cpx #NVS
  bne -
.end
  stx nnext
  lda #1
  sta listready
nmi_rts
  rts

nmi
  rti

irq_bottom
  pha
  txa
  pha
  tya
  pha
  lda #$ff
  sta $d019
  lda d011v
  sta $d011
  and #7
  sta hys
  lda #$18
  sta $d016
  lda d018v
  sta $d018
  lda wcol
  sta $d021
  lda $d01e                 ; what happened behind the bar does not count
  lda $d01f
  lda listready
  bne +
  jmp .keep
+ ldx nnext
  stx nshow
  dex
  bmi +
- lda nxl,x
  sta hxl,x
  lda nxm,x
  sta hxm,x
  lda ny,x
  sta hy,x
  lda np,x
  sta hp,x
  lda nc,x
  sta hc,x
  lda nid,x
  sta hid,x
  dex
  bpl -
+ lda pl_xl
  sta hkxl
  lda pl_xh
  sta hkxh
  lda pl_y
  sta hky
  lda nkp
  sta hkp
  lda npp
  sta hpp
  lda nkc
  sta hkc
  lda nken
  sta hken
  lda #0
  sta listready
.keep
  ; sprites 0 and 1: kayak and paddle
  lda hkxl
  sta $d000
  sta $d002
  lda hky
  sta $d001
  sta $d003
  lda hkp
  sta SCRA+$3f8
  sta SCRB+$3f8
  lda hpp
  sta SCRA+$3f9
  sta SCRB+$3f9
  lda hkc
  sta $d027
  lda #8
  sta $d028
  lda hken
  sta ien
  lda hkxh
  beq +
  lda #3
+ sta imsb
  ldx #5                    ; nobody on sprites 2-7 yet
  lda #NVS
- sta hwobj+2,x
  dex
  bpl -
  ldx #0
- cpx nshow
  bcs .d6
  cpx #6
  bcs .d6
  txa
  asl
  tay
  lda hxl,x
  sta $d004,y
  lda hy,x
  sta $d005,y
  lda hp,x
  sta SCRA+$3fa,x
  sta SCRB+$3fa,x
  lda hc,x
  sta $d029,x
  lda hid,x
  sta hwobj+2,x
  lda hxm,x
  beq +
  lda imsb
  ora bits+2,x
  sta imsb
+ lda ien
  ora bits+2,x
  sta ien
  inx
  bne -
.d6
  lda imsb
  sta $d010
  lda ien
  sta $d015
  stx mux_k
  inc frameflag
  jsr mux_sched
  pla
  tay
  pla
  tax
  pla
  rti

irq_chain
  pha
  txa
  pha
  tya
  pha
  lda #$ff
  sta $d019
  jsr set_one
  jsr mux_sched
  pla
  tay
  pla
  tax
  pla
  rti

irq_status
  pha
  txa
  pha
  tya
  pha
  lda #$ff
  sta $d019
  jsr do_status
  pla
  tay
  pla
  tax
  pla
  rti

; Line 228 on. y scroll 7 goes in during line 229, after a row starting there (scroll 5)
; has begun: then no row starts before line 231, where row 22 begins whatever the river's
; scroll is. Late in line 230 another screen and one background colour.
do_status
  ldy #STATUS_LINE
- cpy $d012
  bcs -
  iny
  lda #$07
  ora denv
  pha
  pla
  sta $d011
- cpy $d012
  bcs -
  ldy #$82                  ; STSCR, charset: only fetched in line 231, so early is fine
  sty $d018
  ldy hys
  ldx splitwait,y           ; shorter where line 229 fetches a row
- dex
  bne -
  lda barcol
  ldx #$08
split_write                 ; behind the right edge of line 230, before the text in 231
  stx $d016
  sta $d021
  jsr coll_read             ; the last zone (the kayak ends at line 219 at the latest)
  lda #BOTTOM_LINE
  sta $d012
  lda #<irq_bottom
  sta irqjmp+1
  lda #>irq_bottom
  sta irqjmp+2
  rts

; ---------------------------------------------------------------------------
; End of a zone: read and clear the VIC's collision registers. Until here each of the
; sprites 2-7 showed only the object in hwobj.
coll_read
  lda $d01e
  sta c_ss
coll_read_bg
  lda $d01f
  sta c_sb
  lda c_ss
  lsr
  bcc .nokayak              ; bit 0: the kayak's hull (the paddle does not count)
  lsr
  !for s, 2, 7 {
    lsr
    bcc +
    ldy hwobj+s
    sta itmp3
    lda #1
    sta vhit,y
    lda itmp3
+
  }
.nokayak
  lda c_sb
  beq .out
  lsr
  bcc +
  inc khit
  ldy #1
  sty kbg
+ lsr
  !for s, 2, 7 {
    lsr
    bcc +
    ldy hwobj+s
    sta itmp3
    lda #1
    sta vbg,y
    lda itmp3
+
  }
.out
  rts

; next object of the chain: set it now, at its line, or skip it
mux_sched
.again
  ldx mux_k
  cpx nshow
  bcs .tostatus
  lda hy-6,x                ; its hardware sprite is free 22 lines after the last use
  clc
  adc #22
  bcs .tostatus
  cmp #STATUS_LINE-9        ; (would show a few lines only, and delay the split)
  bcs .tostatus
  sta itmp
  lda hy,x
  sec
  sbc itmp
  bcc .skip
  cmp #2
  bcc .skip
  bit $d011
  bmi .sched
  lda $d012
  cmp #BOTTOM_LINE          ; still in the bottom interrupt
  bcs .sched
  clc
  adc #2
  cmp itmp
  bcc .sched
- lda $d012
  cmp itmp
  bcc -
  jsr set_one
  jmp .again
.skip
  inc mux_k
  jmp .again
.sched
  lda itmp
  sta $d012
  lda #<irq_chain
  sta irqjmp+1
  lda #>irq_chain
  sta irqjmp+2
  rts
.tostatus
  bit $d011
  bmi .stsched
  lda $d012
  cmp #BOTTOM_LINE
  bcs .stsched
  cmp #STATUS_LINE-2
  bcc .stsched
- lda $d012
  cmp #STATUS_LINE
  bcc -
  jmp do_status
.stsched
  lda #STATUS_LINE
  sta $d012
  lda #<irq_status
  sta irqjmp+1
  lda #>irq_status
  sta irqjmp+2
  rts

; list entry mux_k -> hardware sprite 2 + mux_k mod 6
set_one
  jsr coll_read
  ldx mux_k
  inc mux_k
  lda hwtab,x
  sta itmp2
  asl
  tay
  lda hxl,x
  sta $d000,y
  lda hy,x
  sta $d001,y
  ldy itmp2
  lda hp,x
  sta SCRA+$3f8,y
  sta SCRB+$3f8,y
  lda hc,x
  sta $d027,y
  lda hid,x
  sta hwobj,y
  lda $d010
  and nbits,y
  sta itmp3
  lda hxm,x
  beq +
  lda bits,y
  ora itmp3
  sta itmp3
+ lda itmp3
  sta $d010
  rts

; ============================================================================
!zone test
!if TEST {
; section 1: follow the racing line, roll in the window. Section 2: sprint, never steer.
autopilot
  lda #0
  sta joy
  sta firedge
  lda state
  bne .out
  lda level
  cmp #STARTLEVEL
  beq +
  lda #1
  sta joy
  rts
+ lda caps
  beq .steer
  jsr roll_window
  bcc .out
  inc firedge
.out
  rts
.steer
  lda vy                    ; out of an eddy
  cmp #14
  bcs +
  lda #1
  sta joy
+ jsr kayak_row
  lda krow
  clc
  adc #3
  sta krow
  bcc +
  inc krow+1
+ jsr path_at
  sta tmp
  lda pl_xh
  lsr
  lda pl_xl
  ror
  sec
  sbc tmp
  bcs .toright
  cmp #<(-3)
  bcs .out
  lda joy                   ; right
  ora #8
  sta joy
  rts
.toright
  cmp #4
  bcc .out
  lda joy
  ora #4
  sta joy
  rts
}

; ============================================================================
; voices: 1 melody, 3 bass, 2 the river's noise and every effect
!zone sound
sid_init
  ldx #$18
  lda #0
- sta $d400,x
  dex
  bpl -
  lda #$0f
  sta $d418
  lda #$06
  sta $d403
  lda #$0a
  sta $d405
  lda #$08
  sta $d40a
  lda #$04
  sta $d411
  lda #$09
  sta $d413
  rts

sound_tick
  jsr sfx_tick
  jmp music_tick

; A = effect; plays if not quieter than the one running
play_sfx
  stx tmp2
  tax
  lda sfxt
  beq +
  lda sfx_prio,x
  cmp sfxprio
  bcc .no
+ stx sfxid
  lda sfx_prio,x
  sta sfxprio
  lda sfx_len,x
  sta sfxt
  lda sfx_f,x
  sta sfxf
  lda sfx_d,x
  sta sfxd
  lda #0
  sta $d40b
  lda sfx_ad,x
  sta $d40c
  lda sfx_sr,x
  sta $d40d
  lda sfxf
  sta $d408
  lda sfx_w,x
  sta $d40b
.no
  ldx tmp2
  rts

sfx_tick
  lda sfxt
  beq .river
  dec sfxt
  beq .off
  lda sfxf
  clc
  adc sfxd
  sta sfxf
  sta $d408
  rts
.off
  lda #0
  sta sfxprio
  sta $d40b
  lda #$90                  ; the river comes back softly
  sta $d40c
  lda #$40
  sta $d40d
  lda #$81
  sta $d40b
.river                      ; faster water sounds brighter
  lda state
  cmp #ST_TITLE
  beq .calm
  lda vy
  !byte $2c
.calm
  lda #16
  lsr
  sta tmp
  lda rnd
  and #3
  clc
  adc tmp
  adc #8
  sta $d408
  lda #$40
  sta $d40d
  lda #$81
  sta $d40b
  jmp rand

; A/Y = song, X = tempo
music_start
  sta mus_p
  sty mus_p+1
  stx mus_tempo
  lda #1
  sta mus_loop
  bne +
music_jingle
  sta mus_p
  sty mus_p+1
  stx mus_tempo
  lda #0
  sta mus_loop
+ lda #1
  sta mus_t
  sta mus_on
  lda #0
  sta mus_i
  rts

music_tick
  lda mus_on
  bne +
  rts
+ dec mus_t
  beq .step
  lda mus_t
  cmp #1
  bne +
  lda #$40                  ; gates off
  sta $d404
  lda #$10
  sta $d412
+ rts
.step
  lda mus_tempo
  sta mus_t
  ldy mus_i
  lda (mus_p),y
  cmp #$ff
  bne +
  lda mus_loop
  beq .stop
  ldy #0
  sty mus_i
  lda (mus_p),y
+ tax
  beq +
  lda notes_lo,x
  sta $d40e
  lda notes_hi,x
  sta $d40f
  lda #$0a
  sta $d413
  lda #$08
  sta $d414
  lda #$11
  sta $d412
+ iny
  lda (mus_p),y
  tax
  beq +
  lda notes_lo,x
  sta $d400
  lda notes_hi,x
  sta $d401
  lda #$09
  sta $d406
  lda #$41
  sta $d404
+ iny
  sty mus_i
  rts
.stop
  lda #0
  sta mus_on
  lda #$40
  sta $d404
  lda #$10
  sta $d412
  rts

; ============================================================================
; the water runs: rotate one class of water chars up by a line
!zone water
!macro rotate .cls {
  ldx #24
.l
  lda CHARSET + (64+.cls*8)*8, x
  pha
  !for .i, 0, 6 {
    lda CHARSET + (64+.cls*8)*8 + .i + 1, x
    sta CHARSET + (64+.cls*8)*8 + .i, x
  }
  lda CHARSET + (64+.cls*8)*8 + 32, x
  sta CHARSET + (64+.cls*8)*8 + 7, x
  !for .i, 0, 6 {
    lda CHARSET + (64+.cls*8)*8 + 32 + .i + 1, x
    sta CHARSET + (64+.cls*8)*8 + 32 + .i, x
  }
  pla
  sta CHARSET + (64+.cls*8)*8 + 39, x
  txa
  sec
  sbc #8
  tax
  bmi .e
  jmp .l
.e
}
animate_water
  lda dy                    ; not at full speed: nobody sees it, and time is short
  cmp #3
  bcc +
  rts
+ lda frame
  and #1
  beq +
  jmp .foam
+ lda frame
  and #2
  bne .fast
  lda frame
  and #4
  bne .fast
  +rotate 1
  rts
.fast
  +rotate 2
  rts
.foam
  +rotate 3
  rts

; ============================================================================
!zone misc
wait_frame
- lda frameflag
  beq -
  lda #0
  sta frameflag
  inc frame
  rts

read_joy
  lda $dc00
  eor #$ff
  and #$1f
  sta joy
  lda #0
  sta firedge
  lda joy
  and #$10
  beq +
  lda joyold
  and #$10
  bne +
  inc firedge
+ lda joy
  sta joyold
  rts

; A/Y = [column, row, colour, text..., 0] -> both river screens
print_both
  sta ptr
  sty ptr+1
  ldy #0
  lda (ptr),y
  sta pcol
  iny
  lda (ptr),y
  tax
  iny
  lda (ptr),y
  sta tmpcol
  lda rowlo,x
  clc
  adc pcol
  sta sptr
  sta sptr2
  sta colptr
  lda rowhi,x
  adc #0
  pha
  clc
  adc #>SCRA
  sta sptr+1
  adc #4
  sta sptr2+1
  pla
  clc
  adc #$d8
  sta colptr+1
  lda ptr
  clc
  adc #3
  sta ptr
  bcc +
  inc ptr+1
+ ldy #0
- lda (ptr),y
  beq +
  sta (sptr),y
  sta (sptr2),y
  lda tmpcol
  sta (colptr),y
  iny
  bne -
+ rts

; A = BCD -> A = high digit, tmp = low digit (screen codes)
bcd_digits
  pha
  and #$0f
  ora #$30
  sta tmp
  pla
  lsr
  lsr
  lsr
  lsr
  ora #$30
  rts

hud_draw
  lda timeleft
  ldx #5
  jsr put_bcd
  lda score
  ldx #16
  jsr put_bcd
  lda score+1
  ldx #18
  jsr put_bcd
  lda score+2
  ldx #20
  jsr put_bcd
  lda gatesok
  ldx #29
  jsr put_bcd
  lda boats
  ora #$30
  sta BARROW+39
  rts
put_bcd
  jsr bcd_digits
  sta BARROW,x
  lda tmp
  sta BARROW+1,x
  rts

; message line, centred
msg_show
  sta ptr
  sty ptr+1
  ldy #39
  lda #32
- sta MSGROW,y
  sta SCRA+24*40,y
  sta SCRB+24*40,y
  dey
  bpl -
  iny
- lda (ptr),y
  beq +
  iny
  bne -
+ sty tmp
  lda #40
  sec
  sbc tmp
  lsr
  tax
  ldy #0
- lda (ptr),y
  beq +
  sta MSGROW,x
  sta SCRA+24*40,x          ; never on the picture (the bar covers row 24): c64run's
  sta SCRB+24*40,x          ; --until-text reads the screen that is set at line 0
  inx
  iny
  bne -
+ lda #130
  sta msgtimer
  rts

msg_tick
  lda msgtimer
  beq +
  dec msgtimer
  bne +
  ldy #39
  lda #32
- sta MSGROW,y
  dey
  bpl -
+ rts

; A = low two BCD digits, X = the two above
add_score
  sed
  clc
  adc score+2
  sta score+2
  txa
  adc score+1
  sta score+1
  lda #0
  adc score
  sta score
  cld
  rts

rand
  lda rnd+1
  lsr
  lda rnd
  ror
  eor rnd+1
  sta rnd+1
  ror
  eor rnd
  sta rnd
  eor rnd+1
  sta rnd+1
  rts

; ============================================================================
bits      !byte 1, 2, 4, 8, 16, 32, 64, 128
nbits     !byte $fe, $fd, $fb, $f7, $ef, $df, $bf, $7f
splitwait !byte 6, 6, 6, 6, 6, 4, 6, 6
hwtab     !byte 2, 3, 4, 5, 6, 7, 2, 3, 4, 5, 6, 7, 2, 3
d018tab   !byte $02, $12
fronthi_tab !byte >SCRA, >SCRB
rowlo  !for i, 0, 24 { !byte <(i*40) }
rowhi  !for i, 0, 24 { !byte >(i*40) }
mul20lo !for i, 0, 140 { !byte <(i*20) }
mul20hi !for i, 0, 140 { !byte >(i*20) }
grasslo !for i, 0, 3 { !byte <(grasstex+i*40) }
grasshi !for i, 0, 3 { !byte >(grasstex+i*40) }
msgcols  !byte 7, 7, 6

;          paddle bump  gate  bad   caps  roll  tick  bottle
sfx_w    !byte $81, $81, $11,  $21,  $81,  $41,  $11,  $11
sfx_ad   !byte $00, $07, $09,  $0a,  $0a,  $09,  $04,  $09
sfx_sr   !byte $40, $00, $00,  $00,  $80,  $00,  $00,  $00
sfx_f    !byte $20, $0a, $38,  $0c,  $50,  $10,  $50,  $40
sfx_d    !byte $00, $ff, $02,  $00,  $fe,  $03,  $00,  $04
sfx_len  !byte 4,   8,   12,   16,   30,   20,   4,    14
sfx_prio !byte 1,   2,   4,    4,    6,    6,    1,    5

bar_text  !scr "time 00  points 000000  gate 00  boats 3"
bar_title !scr "   stick: paddle    fire: roll upright  "
msg_pole   !scr "pole touched! 2 seconds", 0
msg_miss   !scr "gate missed! 3 seconds", 0
msg_wrong  !scr "red counts only upstream!", 0
msg_red    !scr "red gate! 500 points", 0
msg_caps   !scr "capsized! hull lights up = fire", 0
msg_roll   !scr "rolled up again!", 0
msg_lost   !scr "boat lost. on you go", 0
msg_over   !scr "the river keeps your last boat.", 0
msg_time   !scr "time is up.", 0
msg_clear  !scr "finish! every second counts.", 0
msg_bottle !scr "message in a bottle: 5 more seconds", 0

title_texts
  !word tt1, tt2, tt3, tt4, tt5, tt6, tt7, tt8, 0
tt1 !byte 9, 2, 1
    !scr " w i l d w a s s e r ", 0
tt2 !byte 9, 3, 3
    !scr "  three boats, one   ", 0
tt3 !byte 9, 4, 3
    !scr "  river, no time     ", 0
tt4 !byte 9, 6, 5
    !scr " green: go through   ", 0
tt5 !byte 9, 7, 2
    !scr " red: only upstream  ", 0
tt6 !byte 9, 9, 3
    !scr " up: sprint          ", 0
tt7 !byte 9, 10, 3
    !scr " down: brake         ", 0
tt8 !byte 9, 19, 1
    !scr "    fire = start     ", 0
rekord !byte 13, 12, 7
    !scr "record 000000", 0

!source "data.asm"
PRG_END

!if * > BSS { !error "program runs into the arrays at BSS" }
!if BSS_END > SCRA { !error "arrays too long" }
