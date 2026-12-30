.syntax unified
.cpu cortex-m0plus
.thumb
.file 1 "coverage_branch_call.s"
.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
.section .text
.thumb_func
.global reset_handler
.type reset_handler, %function
reset_handler:
    .loc 1 10 0
    movs r0, #0
    .loc 1 11 0
    movs r1, #4
loop:
    .loc 1 13 0
    bl classify
    .loc 1 14 0
    subs r1, #1
    .loc 1 15 0
    bne loop
    .loc 1 16 0
    bkpt #0
.size reset_handler, . - reset_handler
.thumb_func
.global classify
.type classify, %function
classify:
    .loc 1 22 0
    movs r2, #1
    .loc 1 23 0
    ands r2, r1
    .loc 1 24 0
    beq even
    .loc 1 25 0
    adds r0, #1
    .loc 1 26 0
    bx lr
even:
    .loc 1 28 0
    adds r0, #2
    .loc 1 29 0
    bx lr
.size classify, . - classify
