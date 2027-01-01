.syntax unified
.cpu cortex-m0plus
.thumb
.ifdef RP2350
.equ RESETS, 0x40020000
.equ UART0, 0x40070000
.else
.equ RESETS, 0x4000c000
.equ UART0, 0x40034000
.endif
.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr r1, =RESETS
    movs r0, #0
    str r0, [r1]
    ldr r1, =UART0 + 0x24
    movs r0, #26
    str r0, [r1]
    ldr r1, =UART0 + 0x28
    movs r0, #3
    str r0, [r1]
    ldr r1, =UART0 + 0x2c
    movs r0, #96
    str r0, [r1]
    ldr r1, =UART0 + 0x30
    ldr r0, =0x301
    str r0, [r1]
    ldr r1, =UART0 + 0x00
    movs r0, #66
    str r0, [r1]
    movs r0, #10
    str r0, [r1]
loop:
    b loop
.pool
