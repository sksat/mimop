@ RP2040-E6 (datasheet B.4.1). Reports which digital inputs of the pins GPIO26 to GPIO29 are
@ enabled at the start of the application, then what SIO reads from them. All are driven high.

.include "errata.inc"

.equ PADS_GPIO26, 0x4001C06C
.equ IE, 1 << 6
.equ GPIO_IN, 0xD0000004

.thumb_func
start:
    ldr r4, =PADS_GPIO26
.if WORKAROUND
    movs r1, #IE
    ldr r2, =0x3000                 @ the clear alias
    adds r2, r4
    stmia r2!, {r1}
    stmia r2!, {r1}
    stmia r2!, {r1}
    stmia r2!, {r1}
.endif
    movs r5, #0
    movs r6, #0
1:  lsls r0, r6, #2
    ldr r0, [r4, r0]
    movs r1, #IE
    ands r0, r1
    lsrs r0, #6
    lsls r0, r6
    orrs r5, r0
    adds r6, #1
    cmp r6, #4
    bne 1b
    report r5
    ldr r0, =GPIO_IN
    ldr r0, [r0]
    lsls r0, #2
    lsrs r0, #28
    report r0
    finish
.ltorg
