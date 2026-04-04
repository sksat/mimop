@ Absolute value using IT block — exercises Cortex-M33 conditional execution.
@
@ int abs_sum(int a, int b) { return (a < 0 ? -a : a) + (b < 0 ? -b : b); }
@
@ Called with r0 = -5, r1 = 3. Expected result: 8.
@ Writes result to 0x2003FF00, marker 0xDEADBEEF to 0x2003FF04.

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
    @ Set up arguments
    mvn     r0, #4                  @ r0 = -5 (MVN 4 = 0xFFFFFFFB = -5)
    movs    r1, #3                  @ r1 = 3
    bl      abs_sum

    movw    r1, #0xFF00
    movt    r1, #0x2003
    str     r0, [r1]

    movw    r2, #0xBEEF
    movt    r2, #0xDEAD
    str     r2, [r1, #4]

halt:
    b       halt

.thumb_func
abs_sum:
    @ Compute |a| using IT: cmp a, #0; it mi; rsbmi a, a, #0
    cmp     r0, #0
    it      mi
    rsbmi   r0, r0, #0
    @ Compute |b| the same way
    cmp     r1, #0
    it      mi
    rsbmi   r1, r1, #0
    adds    r0, r0, r1
    bx      lr

.pool
