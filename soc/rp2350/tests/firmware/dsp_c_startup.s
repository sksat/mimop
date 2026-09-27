@ Startup for dsp_c.c (DSP extension E2E, Phase R-4).
@ The Rust test pokes in_u32 into SRAM after loading the ELF, then steps
@ until core 0 reaches `dsp_done`.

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
    bl      run_all
.global dsp_done
.thumb_func
dsp_done:
    b       dsp_done
