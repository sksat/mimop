@ Startup for multiword_loop.c (Cortex-M33) - vector table only
.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20080000            @ Initial SP (top of SRAM)
    .word reset_handler + 1     @ Reset vector (defined in C)
