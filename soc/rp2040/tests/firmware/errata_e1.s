@ RP2040-E1 (datasheet B.6.1). Sets a watchdog timeout of 1024 us and counts the time until the
@ reset. Reports it in units of 64 us.

.include "errata.inc"

.equ PSM_WDSEL, 0x40010008
.equ PROC0_AND_PROC1, 3 << 15
.equ LOAD, 0x04
.equ SCRATCH0, 0x0C                 @ 1 after the first start
.equ SCRATCH1, 0x10                 @ elapsed time
.equ ENABLE, 1 << 30

.thumb_func
start:
    ldr r4, =WATCHDOG
    ldr r5, [r4, #SCRATCH0]
    cmp r5, #0
    bne restarted
    movs r5, #1
    str r5, [r4, #SCRATCH0]
    ldr r0, =PSM_WDSEL
    ldr r1, =PROC0_AND_PROC1
    str r1, [r0]
.if WORKAROUND
    ldr r1, =2 * 1024
.else
    ldr r1, =1024
.endif
    str r1, [r4, #LOAD]
    ldr r1, =ENABLE
    ldr r2, =TIMERAWL
    ldr r3, [r2]
    str r1, [r4]
1:  ldr r0, [r2]
    subs r0, r3
    str r0, [r4, #SCRATCH1]
    b 1b

restarted:
    ldr r0, [r4, #SCRATCH1]
    adds r0, #32
    lsrs r0, #6
    report r0
    finish
.ltorg
