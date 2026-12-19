.syntax unified
.cpu cortex-m7
.thumb
.section .vectors,"a",%progbits
.word 0x20020000, reset
.org (16+11)*4
.word dma_irq
.org (16+31)*4
.word i2c_irq
.org (16+35)*4
.word spi_irq

.macro put base, off, value
    ldr r0, =\value
    str r0, [\base, #\off]
.endm
.macro wait base, off, mask
1:  ldr r0, [\base, #\off]
    tst r0, #\mask
    beq 1b
.endm
.macro send byte
    movs r0, #\byte
    strb r0, [r4, #32]
    put r4, 0, 0x1201
.endm
.macro receive offset
    wait r4, 20, 1
    ldrb r0, [r4, #48]
    strb r0, [r6, #\offset]
.endm
.macro stream addr, count, peripheral, buffer, control
    ldr r1, =\addr
    put r1, 4, \count
    put r1, 8, \peripheral
    put r1, 12, \buffer
    put r1, 0, \control
.endm
.macro dma_spi
    put r4, 8, 0x5000c007
    put r4, 12, 0x4400000
    put r4, 4, 4
    put r4, 0, 0x1001
    put r4, 0, 0x1201
.endm
.macro stop
    wait r5, 24, 32
    put r5, 28, 32
.endm
.macro tx byte
    wait r5, 24, 2
    put r5, 40, \byte
.endm

.text
.global reset
.thumb_func
reset:
    ldr r6, =0x20000000
    ldr r3, =0x58024400
    @ HSE / 4 * 400 / 4 = 200 MHz PLL1Q, CPU stays on HSI.
    put r3, 0, 0x50001
    wait r3, 0, 0x20000
    put r3, 0x28, 0x42
    put r3, 0x2c, 0x70004
    put r3, 0x30, 0x103038f
    put r3, 0, 0x1050001
    wait r3, 0, 0x2000000
    put r3, 0xf0, 0x3000
    put r3, 0xd8, 1
    put r3, 0xe0, 0x200001
    put r3, 0xe8, 0x200000
    put r3, 0xf4, 0xa0
    ldr r3, =0xe000e100
    put r3, 0, 0x80000800
    put r3, 4, 8

    ldr r3, =0x58020000
    put r3, 0, 0x100
    ldr r4, =0x40013000
    put r4, 8, 0x50000007
    put r4, 12, 0x4400000
    put r4, 4, 3
    put r4, 0, 0x1001
    send 0
    movs r7, #1
    receive 0
    send 42
    receive 1
    send 73
    ldr r0, [r4, #20]
    str r0, [r6, #8]
    receive 2
    wait r4, 20, 8
    str r0, [r6, #12]
    put r4, 24, 24
    ldr r0, [r4, #20]
    str r0, [r6, #16]
    put r3, 20, 16
    put r4, 0, 0
    put r4, 4, 0
    put r4, 0, 0x1001
    put r3, 20, 0
    send 128
    movs r7, #2
    receive 3
    send 0
    receive 4
    mov r8, #0
    put r4, 16, 1
    send 0
    movs r7, #3
1:  cmp r8, #0
    beq 1b
    put r3, 20, 16

    @ SPI4 uses PCLK2. RX stream 0 interrupts after the last byte.
    ldr r4, =0x40013400
    ldr r3, =0x40020800
    put r3, 0, 83
    put r3, 4, 84
    ldr r3, =0x24000000
    put r3, 0, 0x87654321
    stream 0x40020010, 4, 0x40013430, 0x24000004, 0x411
    stream 0x40020028, 4, 0x40013420, 0x24000000, 0x441
    mov r8, #0
    dma_spi
    movs r7, #4
1:  cmp r8, #0
    beq 1b

    ldr r4, =0x58001400
    ldr r3, =0x58025800
    put r3, 0, 11
    put r3, 4, 12
    ldr r3, =0x38000000
    put r3, 0, 0x12345678
    stream 0x58025408, 4, 0x58001430, 0x38000004, 0x81
    stream 0x5802541c, 4, 0x58001420, 0x38000000, 0x91
    dma_spi
    movs r7, #5
    ldr r4, =0x58025400
    wait r4, 0, 2
    put r4, 4, 0xff

    ldr r5, =0x40005400
    put r5, 16, 0x1f1f
    put r5, 0, 1
    put r5, 4, 0x020220a0
    movs r7, #6
    tx 0
    tx 39
    stop
    put r5, 4, 0x120a0
    tx 0
    wait r5, 24, 64
    put r5, 4, 0x020124a0
    wait r5, 24, 4
    ldr r0, [r5, #36]
    strb r0, [r6, #20]
    stop
    put r5, 4, 0x020120a2
    movs r7, #7
    wait r5, 24, 16
    put r5, 28, 16
    stop

    @ Two STOPs bracket programming and random read. TC issues repeated START.
    mov r8, #0
    mov r9, #0
    put r5, 0, 0x77
    put r5, 4, 0x020220a0
    movs r7, #8
1:  cmp r9, #2
    bne 1b
    put r5, 0, 1

    ldr r5, =0x58001c00
    put r5, 16, 0x1f1f
    ldr r3, =0x58025800
    put r3, 8, 13
    put r3, 12, 14
    ldr r3, =0x38000000
    put r3, 8, 0xbbaa00
    stream 0x58025430, 2, 0x58001c24, 0x3800000c, 0x81
    stream 0x58025444, 3, 0x58001c28, 0x38000008, 0x91
    put r5, 0, 0xc001
    put r5, 4, 0x020320a0
    movs r7, #9
    stop
    wait r4, 0, 0x2000
    put r4, 0x44, 0
    put r4, 4, 0xf000
    stream 0x58025444, 1, 0x58001c28, 0x38000008, 0x91
    put r5, 4, 0x120a0
    wait r5, 24, 64
    put r5, 4, 0x020224a0
    movs r7, #10
    stop
    wait r4, 0, 0x200
    movs r7, #11
done:
    b done

.thumb_func
spi_irq:
    wait r4, 20, 1
    ldrb r0, [r4, #48]
    strb r0, [r6, #5]
    put r4, 16, 0
    mov r8, #1
    bx lr
.thumb_func
dma_irq:
    ldr r1, =0x40020000
    wait r1, 0, 32
    put r1, 8, 32
    mov r8, #1
    bx lr
.thumb_func
i2c_irq:
    ldr r0, [r5, #24]
    tst r0, #16
    bne done
    tst r0, #2
    beq 1f
    cmp r8, #1
    ite eq
    moveq r1, #85
    movne r1, #8
    str r1, [r5, #40]
    add r8, #1
    bx lr
1:  tst r0, #64
    beq 2f
    put r5, 4, 0x020124a0
    bx lr
2:  tst r0, #4
    beq 3f
    ldr r1, [r5, #36]
    strb r1, [r6, #21]
3:  tst r0, #32
    beq 4f
    put r5, 28, 32
    add r9, #1
    cmp r9, #1
    bne 4f
    put r5, 4, 0x120a0
4:  bx lr
