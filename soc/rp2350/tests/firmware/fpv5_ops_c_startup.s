@ Startup wrapper for fpv5_ops_c.c: enable CP10/CP11 full access in CPACR,
@ call run_all(out) with out = 0x2003_0000, then park.

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20040000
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
    ldr     r0, =0x20030000
    bl      run_all
halt:
    b       halt

.pool
