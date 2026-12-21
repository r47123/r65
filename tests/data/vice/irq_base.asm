; irq_base.asm - shared start of the raster-interrupt probes (rastercmp*.asm, collide.asm)
; KERNAL off, CIA interrupts off, and a chain of raster interrupts from a table.
; The effect file sets NH (entries), and the tables:
;   lines  !byte raster line of each entry (< 256)
;   modes  !byte 0 = double IRQ (handler entered at a stable cycle), 1 = raw IRQ
;   hlo/hhi      the handler; it ends with  jmp next
; and the routine  init  (called once, interrupts off).
!cpu 6510
za = $f0
zx = $f1
zy = $f2
idx = $f3
!ifndef PAD { PAD = 3 }

* = $0801
!byte $0b,$08,$0a,$00,$9e,$32,$30,$36,$31,$00,$00,$00
* = $080d
start   sei
        lda #$7f
        sta $dc0d
        sta $dd0d
        lda $dc0d
        lda $dd0d
        lda #$35
        sta $01
        lda #<nmi
        sta $fffa
        lda #>nmi
        sta $fffb
        lda #<irq1
        sta $fffe
        lda #>irq1
        sta $ffff
        lda #0
        sta idx
        sta $fb
        lda #$c0
        sta $fc
        jsr init
        lda lines
        sta $d012
        lda #1
        sta $d01a
        lda #$ff
        sta $d019
        cli
; main loop: instructions of 2 to 7 cycles, so the interrupt comes with jitter
main    inc $02             ; a loop whose length changes every pass, so the
        lda $02             ; interrupt meets it at a different phase each frame
        and #7
        tax
-       dex
        bpl -
        lda ($fb),y
        inc $0340,x
        iny
        jmp main
nmi     rti

!macro delay .n {
        !if .n = 1 { !error "delay 1 impossible" }
        !if .n >= 2 {
          !if .n & 1 {
            bit $ea
            !if .n > 3 { !for .i, 1, (.n - 3) / 2 { nop } }
          } else {
            !for .i, 1, .n / 2 { nop }
          }
        }
}

!align 255, 0, 0               ; no page crossings in the timed code below
irq1    sta za
        stx zx
        sty zy
        ldx idx
        lda modes,x
        beq dbl
        lda hlo,x               ; raw: straight to the handler, jitter and all
        sta rawj+1
        lda hhi,x
        sta rawj+2
rawj    jmp $0000
dbl     lda #<irq2
        sta $fffe
        lda #>irq2
        sta $ffff
        inc $d012
        lda #1
        sta $d019
        tsx
        cli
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
irq2    txs
        ldx #8
-       dex
        bne -
        +delay PAD
        lda $d012
        cmp $d012
        beq stable
stable  ldx idx                 ; from here on the cycle is the same every frame
        lda hlo,x
        sta jmpv+1
        lda hhi,x
        sta jmpv+2
jmpv    jmp $0000

next    ldx idx
        inx
        cpx #NH
        bne +
        ldx #0
+       stx idx
        lda lines,x
        sta $d012
        lda #<irq1
        sta $fffe
        lda #>irq1
        sta $ffff
        lda #1
        sta $d019
        lda za
        ldx zx
        ldy zy
        rti
