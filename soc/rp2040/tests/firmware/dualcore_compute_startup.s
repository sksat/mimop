@ Core0 uses scratch bank 5; core1 uses scratch bank 4 for its stack.
.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
