@ max(a, b) using IT — exercises a 1-instruction IT block (mask = 1000).
@
@ int max(int a, int b) { return a > b ? a : b; }
@
@ Called with r0=17, r1=42. Expected result: 42.

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20040000
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    movs    r0, #17
    movs    r1, #42
    bl      max

    movw    r1, #0xFF00
    movt    r1, #0x2003
    str     r0, [r1]

    movw    r2, #0xBEEF
    movt    r2, #0xDEAD
    str     r2, [r1, #4]

halt:
    b       halt

.thumb_func
max:
    @ Compare a with b and select the larger.
    @ If a >= b, keep a (r0); else move b into r0.
    cmp     r0, r1
    it      lt              @ one-instruction IT: on LT, next instruction runs
    movlt   r0, r1
    bx      lr

.pool
