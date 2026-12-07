.syntax unified
.cpu cortex-m33
.thumb
.section .vectors, "ax"
.align 2
.word 0x20080000
.word reset_handler + 1
