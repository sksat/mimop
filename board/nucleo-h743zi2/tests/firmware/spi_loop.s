.include "common.inc"
    movs r7, #0
    ldr r4, =0x40013400
    ldr r0, =RCC
    mov r1, #(1<<13)
    str r1, [r0, #0xf0]
    @ SPI4 uses PCLK2 / 64.
    ldr r0, =0x50000007
    str r0, [r4, #8]
    mov r0, #0x4400000
    str r0, [r4, #12]
    movw r0, #0x1001
    str r0, [r4]
    movw r3, #0x1201
    movs r2, #1
again:
    strb r7, [r4, #32]
    str r3, [r4]
1:  ldr r0, [r4, #20]
    tst r0, r2
    beq 1b
    ldrb r0, [r4, #48]
    uxtb r1, r7
    cmp r0, r1
    bne failed
    adds r7, #1
    b again
failed:
    b failed
