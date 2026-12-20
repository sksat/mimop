.syntax unified
.cpu cortex-m4
.thumb
.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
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
    ldr r7, =0x40020000
    ldr r1, =0x40023800
    put r1, 48, 3
    put r1, 64, 0x200000
    put r1, 68, 4096
    put r7, 0, 0xa800
    ldr r2, =0x40020400
    put r2, 24, 64
    put r2, 0, 0xa1000
    put r2, 4, 0x300
    ldr r0, [r6, #4]
    cmp r0, #2
    bne 2f
    put r7, 0, 0
    put r2, 0, 0x1000
    b transfer
2:
    cbnz r0, wrong
    put r7, 32, 0x55500000
    put r2, 36, 0x44
    b transfer
wrong:
    put r7, 32, 0x66600000
    put r2, 36, 0x55
transfer:
    put r4, 0, 0x354
    put r2, 24, 0x400000
    frame 0
    frame 11
    put r2, 24, 64
    put r2, 24, 0x400000
    frame 128
    frame 0
    strb r0, [r6]
    put r2, 24, 64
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
