@ RP2350-E9 (datasheet D.5.1). GPIO3 has the pull-down and no other load. Reports its input
@ while the output drives it high, then after the output is off.

.include "errata.inc"

.equ PAD, 0x40038004 + 4 * 3
.equ PAD_SET, PAD + 0x2000
.equ PAD_CLR, PAD + 0x3000
.equ GPIO_CTRL, 0x40028004 + 8 * 3
.equ SIO, 0xD0000000
.equ GPIO_IN, 0x04
.equ GPIO_OUT_SET, 0x18
.equ GPIO_OE_SET, 0x38
.equ GPIO_OE_CLR, 0x40
.equ PDE, 1 << 2
.equ IE, 1 << 6

.macro delay
    movs r0, #50
1:  subs r0, #1
    bne 1b
.endm

.macro report_input
    ldr r0, [r4, #GPIO_IN]
    ubfx r0, r0, #3, #1
    report r0
.endm

.thumb_func
start:
    li r0, 0x40023000               @ RESETS_RESET_CLR: IO_BANK0 and PADS_BANK0
    movw r1, #1 << 6 | 1 << 9
    str r1, [r0]
    li r0, GPIO_CTRL
    movs r1, #5                     @ SIO
    str r1, [r0]
    li r0, PAD
    movs r1, #PDE | IE
    str r1, [r0]
    li r4, SIO
    movs r5, #1 << 3
    str r5, [r4, #GPIO_OUT_SET]
    str r5, [r4, #GPIO_OE_SET]
    delay
    report_input

    movs r6, #IE
.if WORKAROUND
    li r0, PAD_CLR
    str r6, [r0]
.endif
    str r5, [r4, #GPIO_OE_CLR]
    delay
.if WORKAROUND
    li r0, PAD_SET                  @ enable the input only for the read
    str r6, [r0]
    dsb
    nop
    nop
    nop
.endif
    report_input
.if WORKAROUND
    li r0, PAD_CLR
    str r6, [r0]
.endif
    finish
.ltorg
