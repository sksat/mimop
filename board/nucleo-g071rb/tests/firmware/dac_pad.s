.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =0x4002103c
    ldr r1, =0x20000000
    str r1, [r0]
    ldr r0, =0x40007400
    movs r1, #1
    str r1, [r0]
    lsls r1, r1, #11
    str r1, [r0, #8]
1:  wfi
    b 1b
