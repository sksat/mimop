@ Core0 uses scratch bank 5; core1 (asleep in WFE) has its stack in scratch bank 4.
.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
