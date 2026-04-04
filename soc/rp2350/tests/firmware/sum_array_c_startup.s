@ Startup wrapper for sum_array_c.c — calls sum_array with a 5-element
@ array and stores the result. Expected result: 150.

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
    movw    r0, #:lower16:arr
    movt    r0, #:upper16:arr
    movs    r1, #5
    bl      sum_array

    movw    r1, #0xFF00
    movt    r1, #0x2003
    str     r0, [r1]

    movw    r2, #0xBEEF
    movt    r2, #0xDEAD
    str     r2, [r1, #4]

halt:
    b       halt

.align 2
arr:
    .word 10
    .word 20
    .word 30
    .word 40
    .word 50

.pool
