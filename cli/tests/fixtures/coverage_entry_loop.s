.syntax unified
.cpu cortex-m0plus
.thumb
.file 1 "coverage_entry_loop.s"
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
    movs r0, #3
    bl loop_fn
    bkpt #0
.size reset_handler, . - reset_handler
.thumb_func
.global loop_fn
.type loop_fn, %function
loop_fn:
    .loc 1 20 0
    subs r0, #1
    bne loop_fn
    bx lr
.size loop_fn, . - loop_fn
