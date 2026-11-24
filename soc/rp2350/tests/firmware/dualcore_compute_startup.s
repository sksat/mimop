@ Core0 stack is in SRAM bank 9; core1 stack is in SRAM bank 8.
.syntax unified
.cpu cortex-m33
.thumb
.section .vectors, "ax"
.align 2
    .word 0x20082000
    .word reset_handler + 1
