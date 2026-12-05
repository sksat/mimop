@ Startup for sdk_mc_launch.c (RP2040 / Cortex-M0+): core 0 calls
@ sdk_mc_main, which launches core 1 through pico-sdk's
@ multicore_launch_core1_raw, then stores the returned value.

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.global sdk_mc_vectors
sdk_mc_vectors:
.align 2
    .word 0x20040000
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    bl      sdk_mc_main
    ldr     r1, =0x2003FF00
    str     r0, [r1]
.global sdk_mc_done
.thumb_func
sdk_mc_done:
    b       sdk_mc_done

.ltorg
