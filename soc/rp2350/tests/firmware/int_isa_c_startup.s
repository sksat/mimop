@ Startup for int_isa_c.c (Thumb-32 integer ISA E2E, Phase R-4).
@ The Rust test pokes the inputs (in_u32 / in_u64 / src_struct) into SRAM
@ after loading the ELF, then steps until core 0 reaches `int_isa_done`.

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
.global int_isa_done
.thumb_func
int_isa_done:
    b       int_isa_done
