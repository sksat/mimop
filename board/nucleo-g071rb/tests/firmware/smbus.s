.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.org (16+23)*4
.word i2c_irq + 1

.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =0x4002103c
    ldr r1, =1<<21
    str r1, [r0]
    ldr r4, =0x40005400
    ldr r5, =0x20000000
    movs r6, #0
    ldr r0, =0xe000e100
    ldr r1, =1<<23
    str r1, [r0]
    ldr r1, =0xa100ad  @ SMBus default address, SBC, PEC and interrupts
    str r1, [r4]
1:  wfi
    b 1b

.thumb_func
i2c_irq:
    ldr r0, [r4, #24]
    orrs r6, r0
    movs r1, #8
    tst r0, r1
    beq 1f
    ldr r2, =0x04020000  @ One data byte followed by PEC
    str r2, [r4, #4]
1:  movs r1, #4
    tst r0, r1
    beq 2f
    ldr r2, [r4, #36]
    stmia r5!, {r2}
2:  ldr r1, =0x20000008
    str r6, [r1]
    ldr r1, =0x828
    ands r0, r1
    str r0, [r4, #28]
    bx lr
