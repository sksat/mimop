.include "common.inc"
.section .text, "ax", %progbits
.macro put base, offset, value
    ldr r0, =\value
    str r0, [\base, #\offset]
.endm
.macro wait_set base, offset, mask
1:  ldr r0, [\base, #\offset]
    tst r0, #\mask
    beq 1b
.endm
.macro frame byte
    wait_set r4, 8, 2
    movs r0, #\byte
    strb r0, [r4, #12]
    wait_set r4, 8, 1
    ldrb r0, [r4, #12]
.endm
.macro address addr
    put r5, 0, 0x501
    wait_set r5, 20, 1
    put r5, 16, \addr
1:  ldr r0, [r5, #20]
    tst r0, #1024
    bne nack
    tst r0, #2
    beq 1b
.endm
.macro send byte
    put r5, 16, \byte
    wait_set r5, 20, 4
.endm
.macro random_read
    address 160
    ldr r0, [r5, #24]
    send 0
    address 161
.endm
.macro stopped
1:  ldr r0, [r5]
    tst r0, #512
    bne 1b
.endm
.macro receive index
    ldr r0, [r5, #16]
    strb r0, [r6, #\index]
.endm
.thumb_func
.global reset
reset:
    ldr r4, =0x40013000
    ldr r5, =0x40005400
    ldr r6, =0x20000000
    ldr r7, =GPIOA
    ldr r1, =RCC
    put r1, 24, 0x100d
    put r1, 28, 0x200000
    ldr r2, =0x40010c00
    ldr r3, =0x40010000
    put r7, 16, 16
    put r7, 0, 0x44424444
    ldr r0, [r6, #4]
    cmp r0, #2
    beq transfer
    cmp r0, #1
    beq wrong
    put r3, 4, 2
    b modes
wrong:
    put r3, 4, 1
modes:
    put r7, 0, 0xa4a24444
    put r2, 4, 0x444444ee
transfer:
    put r4, 0, 0x344
    put r7, 20, 16
    frame 0
    frame 11
    put r7, 16, 16
    put r7, 20, 16
    frame 128
    frame 0
    strb r0, [r6]
    put r7, 16, 16
    put r5, 4, 16
    put r5, 28, 80
    put r5, 32, 17
    address 160
    ldr r0, [r5, #24]
    send 0
    send 42
    put r5, 0, 513
    stopped
    random_read
    put r5, 0, 1
    ldr r0, [r5, #24]
    put r5, 0, 513
    wait_set r5, 20, 64
    receive 1
done:
    b done
nack:
    movs r0, #1
    strb r0, [r6, #1]
    b done
