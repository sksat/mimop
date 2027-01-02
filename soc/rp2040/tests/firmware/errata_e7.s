@ RP2040-E7 (datasheet B.2.1). Waits for 100 us. Reports 1 at the end.

.include "errata.inc"

.equ XOSC_COUNT, XOSC + 0x1C

.thumb_func
start:
.if WORKAROUND
    delay_us 100
.else
    movs r2, #5                     @ COUNT has 8 bits: 5 * 240 cycles of 12 MHz
    ldr r0, =XOSC_COUNT
2:  movs r1, #240
    str r1, [r0]
1:  ldr r1, [r0]
    cmp r1, #0
    bne 1b
    subs r2, #1
    bne 2b
.endif
    movs r0, #1
    report r0
    finish
.ltorg
