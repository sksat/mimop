.syntax unified
.cpu cortex-m0plus
.thumb
.file 1 "coverage_loop.s"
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
loop:
    .loc 1 12 0
    bl callee
    .loc 1 13 0
    b loop
.size reset_handler, . - reset_handler
.thumb_func
.global callee
.type callee, %function
callee:
    .loc 1 20 0
    adds r0, #1
    .loc 1 21 0
    bx lr
.size callee, . - callee
.thumb_func
.global unreached
.type unreached, %function
unreached:
    .loc 1 30 0
    movs r1, #1
    .loc 1 31 0
    bx lr
.size unreached, . - unreached
