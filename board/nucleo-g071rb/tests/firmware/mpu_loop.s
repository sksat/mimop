@ An unprivileged Thread loop under a code and a data region, like a Tock app,
@ interrupted by nothing: every fetch and data access takes the checked step.

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "a", %progbits
    .word 0x20002000
    .word reset + 1

.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =0xe000ed90
    ldr r1, =0x08000010         @ region 0: first 256 bytes, RO executable
    str r1, [r0, #12]
    ldr r1, =0x0600000f
    str r1, [r0, #16]
    ldr r1, =0x20001011         @ region 1: 4 KiB data and stack, RW XN
    str r1, [r0, #12]
    ldr r1, =0x13000017
    str r1, [r0, #16]
    movs r1, #5
    str r1, [r0, #4]
    ldr r2, =0x20001000
    ldr r1, =0x20002000
    mov sp, r1
    movs r1, #1
    msr control, r1
    isb
again:
    movs r0, #64
loop:
    adds r1, r1, #3
    eors r1, r0
    str r1, [r2]
    ldr r1, [r2]
    push {r0-r3}
    pop {r0-r3}
    subs r0, r0, #1
    bne loop
    b again
