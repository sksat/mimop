.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.macro wait_i2c flag
    movs r2, #\flag
1:  ldr r1, [r5, #24]
    tst r1, r2
    beq 1b
.endm
.macro stopf
    wait_i2c 32
    str r2, [r5, #28]
.endm
.macro put byte
    wait_i2c 2
    movs r0, #\byte
    str r0, [r5, #40]
.endm
.macro seek
    ldr r0, =0x000120a0
    str r0, [r5, #4]
    put 0
    wait_i2c 64
.endm

.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    movs r7, #0
    ldr r5, =0x40005400
    ldr r0, =0x4002103c
    ldr r1, =0x200000
    str r1, [r0]
    ldr r0, =0x4f4f
    str r0, [r5, #16]
    movs r0, #1
    str r0, [r5]
again:
    ldr r0, =0x020220a0
    str r0, [r5, #4]
    put 0
    wait_i2c 2
    uxtb r0, r7
    str r0, [r5, #40]
    stopf
    seek
    ldr r0, =0x020124a0
    str r0, [r5, #4]
    wait_i2c 4
    ldr r0, [r5, #36]
    stopf
    uxtb r1, r7
    cmp r0, r1
    bne failed
    adds r7, #1
    b again
failed:
    b failed
