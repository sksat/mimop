.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr r1, =0x400140CC
    movs r0, #5
    str r0, [r1]
    ldr r1, =0xD0000024
    movs r6, #1
    lsls r6, r6, #25
    str r6, [r1]
    ldr r4, =0xD000001C
loop:
    movs r2, #20
delay:
    subs r2, r2, #1
    bne delay
    str r6, [r4]
    b loop
.pool
