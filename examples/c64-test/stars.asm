; STARS: a very small C64 game, here to show how a game is tested with c64run.
; Joystick in port 2: left/right walk, fire jumps. Collect all five stars.
;   acme -f cbm -o stars.prg stars.asm
!cpu 6510
SCREEN = $0400
xpos = $02
jump = $03                      ; 0 = on the ground, else step in the jump table
left = $04
step = $05
hits = $06

* = $0801
  !byte $0b,$08,10,0,$9e,$32,$30,$36,$31,0,0,0   ; 10 SYS2061
  sei
  ldx #0
- lda #32
  sta SCREEN,x
  sta SCREEN+$100,x
  sta SCREEN+$200,x
  sta SCREEN+$2e8,x
  inx
  bne -
  stx $d020
  stx $d021
  stx jump
  stx step
  stx $d010
  stx $d01c
  ldx #39
- lda #160                      ; the ground
  sta SCREEN+21*40,x
  sta SCREEN+22*40,x
  lda #5
  sta $d800+21*40,x
  lda #9
  sta $d800+22*40,x
  lda text,x
  sta SCREEN+40,x
  lda #1
  sta $d800+40,x
  dex
  bpl -
  lda #40
  sta xpos
  lda #5
  sta left
  ldx #4                        ; five stars, sprites 1-5
- txa
  asl
  tay
  lda starx,x
  sta $d002,y
  lda stary,x
  sta $d003,y
  lda #7
  sta $d028,x
  lda #star/64
  sta SCREEN+$3f9,x
  dex
  bpl -
  lda #14
  sta $d027
  lda #%00111111
  sta $d015
  lda $d01e

frame
- lda $d012
  cmp #251
  bne -
- lda $d012
  cmp #251
  beq -
  inc step
  lda $dc00
  sta hits
  and #4                        ; left
  bne +
  lda xpos
  cmp #26
  bcc +
  dec xpos
  dec xpos
+ lda hits
  and #8                        ; right
  bne +
  lda xpos
  cmp #250
  bcs +
  inc xpos
  inc xpos
+ lda jump
  bne +
  lda hits
  and #16                       ; fire
  bne ++
+ inc jump
  ldx jump
  cpx #jumpend-jumptab
  bcc ++
  lda #0
  sta jump
++ ldx jump
  lda #197
  sec
  sbc jumptab,x
  sta $d001
  lda xpos
  sta $d000
  lda step                      ; walk
  lsr
  lsr
  lsr
  and #1
  clc
  adc #robot/64
  sta SCREEN+$3f8
  lda $d01e                     ; who touches the robot?
  lsr
  bcc frame
  asl
  and $d015
  beq frame
  eor $d015
  sta $d015
  inc SCREEN+40+13
  dec left
  bne frame
  ldx #9
- lda won,x
  sta SCREEN+10*40+15,x
  lda #13
  sta $d800+10*40+15,x
  dex
  bpl -
  lda #1
  sta $d015
  jmp frame

text !scr "       stars 0 of 5                     "
won  !scr "well done!"
starx !byte 80,120,160,200,240
stary !byte 197,155,197,155,197
jumptab !byte 0,6,12,18,23,28,32,36,39,42,44,46,47,48,48,47,46,44,42,39,36,32,28,23,18,12,6
jumpend

!align 63,0
robot
!for f, 0, 1 {
  !byte %00000000,%00011000,%00000000
  !byte %00000000,%00011000,%00000000
  !byte %00000000,%00111100,%00000000
  !byte %00000011,%11111111,%11000000
  !byte %00000011,%11111111,%11000000
  !byte %00000011,%00111100,%11000000
  !byte %00000011,%00111100,%11000000
  !byte %00000011,%11111111,%11000000
  !byte %00000011,%11000011,%11000000
  !byte %00000011,%11111111,%11000000
  !byte %00000000,%00111100,%00000000
  !byte %00001111,%11111111,%11110000
  !byte %00001101,%11111111,%10110000
  !byte %00001101,%11111111,%10110000
  !byte %00001101,%11111111,%10110000
  !byte %00000001,%11111111,%10000000
  !byte %00000001,%10000001,%10000000
  !if f = 0 {
  !byte %00000001,%10000001,%10000000
  !byte %00000001,%10000001,%10000000
  !byte %00000011,%10000001,%11000000
  !byte %00000000,%00000000,%00000000
  } else {
  !byte %00000011,%00000000,%11000000
  !byte %00000011,%00000000,%11000000
  !byte %00000111,%00000000,%11100000
  !byte %00000000,%00000000,%00000000
  }
  !byte 0
}
star
  !byte 0,0,0, 0,0,0, 0,0,0, 0,0,0
  !byte %00000000,%00011000,%00000000
  !byte %00000000,%00011000,%00000000
  !byte %00000000,%00111100,%00000000
  !byte %00000000,%00111100,%00000000
  !byte %00001111,%11111111,%11110000
  !byte %00000111,%11111111,%11100000
  !byte %00000001,%11111111,%10000000
  !byte %00000000,%11111111,%00000000
  !byte %00000000,%11111111,%00000000
  !byte %00000001,%11100111,%10000000
  !byte %00000001,%10000001,%10000000
  !byte 0,0,0, 0,0,0, 0,0,0, 0,0,0, 0,0,0, 0,0,0, 0
