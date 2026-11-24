@ Startup for fp_loop.c (Cortex-M33, hard float): enable CP10/CP11 full
@ access in CPACR, then enter reset_main.

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20080000            @ Initial SP (top of SRAM)
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr     r0, =0xE000ED88     @ CPACR
    ldr     r1, =0x00F00000     @ CP10/CP11 full access
    str     r1, [r0]
    dsb
    isb
    bl      reset_main
halt:
    b       halt

.pool
