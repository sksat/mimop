@ Startup wrapper for it_cond_c.c — calls it_cond_main and stores the
@ pass mask (expected 0x7F) at the firmware_e2e.rs result slot.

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
    bl      it_cond_main

    movw    r1, #0xFF00
    movt    r1, #0x2003
    str     r0, [r1]

    movw    r2, #0xBEEF
    movt    r2, #0xDEAD
    str     r2, [r1, #4]

halt:
    b       halt
