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
    ldr r1, =0x4000c000
    movs r0, #0
    str r0, [r1]
    ldr r1, =0x40034024
    movs r0, #26
    str r0, [r1]
    ldr r1, =0x40034028
    movs r0, #3
    str r0, [r1]
    ldr r1, =0x4003402c
    movs r0, #96
    str r0, [r1]
    ldr r1, =0x40034030
    ldr r0, =0x301
    str r0, [r1]
    ldr r1, =0x40034000
    movs r0, #66
    str r0, [r1]
    movs r0, #10
    str r0, [r1]
loop:
    b loop
.pool
