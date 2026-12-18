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
    movs r7, #0
    ldr r4, =0x40013000
    ldr r0, =0x40021040
    ldr r1, =4096
    str r1, [r0]
    ldr r0, =0x1700
    str r0, [r4, #4]
    ldr r0, =0x35c
    str r0, [r4]
    movs r2, #1
again:
    strb r7, [r4, #12]
1:  ldr r0, [r4, #8]
    tst r0, r2
    beq 1b
    ldrb r0, [r4, #12]
    uxtb r1, r7
    cmp r0, r1
    bne failed
    adds r7, #1
    b again
failed:
    b failed
