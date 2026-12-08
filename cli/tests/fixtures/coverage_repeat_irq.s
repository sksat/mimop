.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
    .space 52
    .word systick_handler + 1
.section .text
.thumb_func
.global reset_handler
.type reset_handler, %function
reset_handler:
    ldr r0, =0x20000000
    ldr r1, =0xe000ed08
    str r0, [r1]
    ldr r1, =0xe000e014
    movs r0, #16
    str r0, [r1]
    ldr r1, =0xe000e018
    movs r0, #0
    str r0, [r1]
    ldr r1, =0xe000e010
    movs r0, #7
    str r0, [r1]
thread_loop:
    bl thread_only
    b thread_loop
.size reset_handler, . - reset_handler
.thumb_func
.global thread_only
.type thread_only, %function
thread_only:
    adds r2, #1
    bx lr
.size thread_only, . - thread_only
.thumb_func
.global systick_handler
.type systick_handler, %function
systick_handler:
    adds r3, #1
    bx lr
.size systick_handler, . - systick_handler
.pool
