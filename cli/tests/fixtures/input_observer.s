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
    ldr r1, =0x40014004
    movs r0, #5
    str r0, [r1]
    ldr r1, =0x400140CC
    str r0, [r1]
    ldr r1, =0xD0000024
    movs r6, #1
    lsls r6, r6, #25
    str r6, [r1]
    ldr r3, =0xD0000004
    ldr r4, =0xD0000014
    ldr r5, =0xD0000018
    movs r7, #1
loop:
    ldr r0, [r3]
    tst r0, r7
    beq low
    str r6, [r4]
    b loop
low:
    str r6, [r5]
    b loop
.pool
