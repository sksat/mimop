.include "common.inc"
.org (16 + 35) * 4
.word spi_irq
.text
.global reset

.macro put base, off, value
    ldr r0, =\value
    str r0, [\base, #\off]
.endm
.macro wait_set base, off, mask
1:  ldr r0, [\base, #\off]
    tst r0, #\mask
    beq 1b
.endm
.macro exchange byte
    put r4, 12, \byte
    wait_set r4, 8, 1
    ldr r0, [r4, #12]
.endm
.macro addr value
    put r5, 0, 0x501
    wait_set r5, 20, 1
    put r5, 16, \value
    wait_set r5, 20, 2
.endm
.macro send value
    wait_set r5, 20, 128
    put r5, 16, \value
.endm
.macro random_read
    addr 0xa0
    ldr r0, [r5, #24]
    send 0
    wait_set r5, 20, 4
    addr 0xa1
.endm
.macro receive offset
    ldr r0, [r5, #16]
    strb r0, [r6, #\offset]
.endm
.macro stopped
1:  ldr r0, [r5, #24]
    tst r0, #2
    bne 1b
.endm

.thumb_func
reset:
    ldr r1, =RCC
    put r1, 20, 1
    put r1, 24, 0x1004
    put r1, 28, 0x200000
    ldr r4, =0x40013000
    ldr r5, =0x40005400
    ldr r6, =0x20000000
    ldr r7, =GPIOA
    put r7, 0, 0x44414444
    put r4, 0, 0x344
    movs r0, #0
    movs r1, #1
    str r1, [r6, #32]
    str r0, [r4, #12]
    wait_set r4, 8, 1
    ldr r0, [r4, #12]
    exchange 0x12
    exchange 0x34
    exchange 0x56
    put r7, 16, 16
    put r7, 20, 16
    exchange 128
    exchange 0
    strb r0, [r6]
    exchange 0
    strb r0, [r6, #1]
    exchange 0
    strb r0, [r6, #2]
    put r7, 16, 16

    ldr r1, =0xe000e104
    put r1, 0, 8
    put r7, 20, 16
    exchange 128
    put r4, 4, 64
    put r4, 12, 0
    wait_set r6, 4, 2
    put r7, 16, 16

    @ DMA1 ch2 must be armed before the first TXE on ch3.
    ldr r2, =0x4002001c
    put r6, 36, 128
    put r2, 8, 0x4001300c
    put r2, 12, 0x20000008
    put r2, 4, 4
    put r2, 0, 0x81
    put r2, 28, 0x4001300c
    put r2, 32, 0x20000024
    put r2, 24, 4
    put r2, 20, 0x91
    put r7, 20, 16
    put r4, 4, 3
    ldr r3, =0x40020000
    wait_set r3, 0, 32
    put r4, 4, 0
    put r7, 16, 16

    @ Standard mode at PCLK1 = 8 MHz, CCR = 8 MHz / (2 * 100 kHz).
    put r5, 4, 8
    put r5, 28, 40
    put r5, 32, 9
    put r5, 0, 1
    ldr r0, =0x501
    movs r1, #2
    str r1, [r6, #32]
    str r0, [r5]
    wait_set r5, 20, 1
    movs r0, #0xa0
    movs r1, #3
    str r1, [r6, #32]
    str r0, [r5, #16]
    wait_set r5, 20, 2
    ldr r0, [r5, #24]
    wait_set r5, 20, 128
    movs r0, #0
    movs r1, #4
    str r1, [r6, #32]
    str r0, [r5, #16]
    send 17
    send 34
    send 51
    send 68
    wait_set r5, 20, 4
    ldr r0, =0x201
    movs r1, #5
    str r1, [r6, #32]
    str r0, [r5]
    stopped

    random_read
    put r5, 0, 1
    ldr r0, [r5, #24]
    put r5, 0, 0x201
    wait_set r5, 20, 64
    receive 12
    stopped

    @ POS shifts the NACK to byte two.
    random_read
    put r5, 0, 0xc01
    ldr r0, [r5, #24]
    put r5, 0, 0x801
    wait_set r5, 20, 4
    put r5, 0, 0xa01
    receive 16
    receive 17
    stopped

    random_read
    ldr r0, [r5, #24]
    wait_set r5, 20, 64
    receive 20
    wait_set r5, 20, 4
    put r5, 0, 1
    receive 21
    put r5, 0, 0x201
    receive 22
    wait_set r5, 20, 64
    receive 23
    stopped

    random_read
    ldr r2, =0x40020080
    put r2, 8, 0x40005410
    put r2, 12, 0x20000018
    put r2, 4, 4
    put r2, 0, 0x81
    put r5, 4, 0x1808
    ldr r0, [r5, #24]
    wait_set r3, 0, 0x2000000
    put r5, 0, 0x201
    stopped
    put r6, 28, 1
1:  wfi
    b 1b

.thumb_func
spi_irq:
    ldr r0, [r4, #12]
    str r0, [r6, #4]
    put r4, 4, 0
    bx lr
