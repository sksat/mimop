@ Startup for fault_bfar_c.c (fault step F2 E2E). Installs a vector table whose
@ HardFault entry is `HardFault_Handler`, an assembly shim that hands the
@ stacked exception frame to the C handler `hardfault_c(uint32_t *frame)`
@ by tail-branching (LR still holds EXC_RETURN, so the C function's own
@ return performs the exception return).

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
vectors:
    .word 0x20040000
    .word reset_handler + 1
    .word hang + 1                  @ 2 NMI
    .word HardFault_Handler + 1     @ 3 HardFault

.section .text
.global reset_handler
reset_handler:
    ldr     r0, =0xE000ED08         @ VTOR
    ldr     r1, =vectors
    str     r1, [r0]
    bl      run
.global fault_bfar_c_done
.thumb_func
fault_bfar_c_done:
    b       fault_bfar_c_done

HardFault_Handler:
    tst     lr, #4
    ite     eq
    mrseq   r0, msp
    mrsne   r0, psp
    b       hardfault_c

hang:
    b       hang
