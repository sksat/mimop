.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "ax"
.word 0x20042000, reset_handler + 1
