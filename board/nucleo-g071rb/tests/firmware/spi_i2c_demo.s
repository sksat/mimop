.syntax unified
.cpu cortex-m0plus
.thumb
.equ SPI1, 0x40013000
.equ I2C1, 0x40005400
.equ DMA, 0x40020000
.equ MUX, 0x40020800
.equ OUT, 0x20000000

.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.org (16+23)*4
.word i2c_irq + 1
.org (16+25)*4
.word spi_irq + 1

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
.macro spi_byte byte
    movs r0, #\byte
    bl exchange
.endm
.macro select
    movs r0, #16
    str r0, [r6, #24]
    str r0, [r6, #40]
.endm
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r4, =SPI1
    ldr r5, =I2C1
    ldr r6, =0x50000000
    ldr r7, =OUT
    ldr r0, =0x40021034
    movs r1, #1
    str r1, [r0]
    str r1, [r0, #4]
    ldr r1, =0x200000
    str r1, [r0, #8]
    ldr r1, =0x1000
    str r1, [r0, #12]
    ldr r0, =0xfffffdff
    str r0, [r6]
    ldr r0, =0x1700
    str r0, [r4, #4]
    ldr r0, =0x344
    str r0, [r4]
    select
    spi_byte 0
    spi_byte 17
    spi_byte 34
    spi_byte 51
    select
    spi_byte 128
    spi_byte 0
    strb r0, [r7]
    spi_byte 0
    strb r0, [r7, #1]
    spi_byte 0
    strb r0, [r7, #2]

    select
    spi_byte 128
    ldr r0, =0xe000e100
    ldr r1, =0x02000000
    str r1, [r0]
    ldr r0, =0x1740
    str r0, [r4, #4]
    movs r0, #0
    strb r0, [r4, #12]
1:  ldrb r0, [r7, #3]
    cmp r0, #0
    beq 1b

    /* RX must be armed before TX can generate clocks. */
    select
    ldr r0, =MUX
    movs r1, #16
    str r1, [r0]
    movs r1, #17
    str r1, [r0, #4]
    movs r1, #10
    str r1, [r0, #8]
    ldr r3, =DMA
    movs r1, #4
    str r1, [r3, #12]
    str r1, [r3, #32]
    str r1, [r3, #52]
    ldr r1, =SPI1+12
    str r1, [r3, #16]
    str r1, [r3, #36]
    ldr r1, =OUT+8
    str r1, [r3, #20]
    ldr r1, =OUT+20
    str r1, [r3, #40]
    movs r0, #128
    str r0, [r1]
    ldr r0, =0x1703
    str r0, [r4, #4]
    movs r0, #129
    str r0, [r3, #8]
    movs r0, #145
    str r0, [r3, #28]
1:  ldr r0, [r3, #12]
    cmp r0, #0
    bne 1b
    movs r0, #16
    str r0, [r6, #24]

    /* 80 low + 80 high. The address-only probe has no software stalls. */
    ldr r0, =0x4f4f
    str r0, [r5, #16]
    movs r0, #1
    str r0, [r5]
    ldr r0, =0x020020a0
    str r0, [r5, #4]
    stopf
    ldr r0, =0x020520a0
    str r0, [r5, #4]
    put 0
    put 170
    put 187
    put 204
    put 221
    stopf

    seek
    ldr r0, =0x000424a0
    str r0, [r5, #4]
    .irp pos,4,5,6,7
    wait_i2c 4
    ldr r0, [r5, #36]
    strb r0, [r7, #\pos]
    .endr
    wait_i2c 64
    ldr r0, =0x4000
    str r0, [r5, #4]
    stopf

    seek
    ldr r0, =I2C1+36
    str r0, [r3, #56]
    ldr r0, =OUT+12
    str r0, [r3, #60]
    movs r0, #129
    str r0, [r3, #48]
    ldr r0, =0x8001
    str r0, [r5]
    ldr r0, =0x020424a0
    str r0, [r5, #4]
    stopf
    movs r0, #1
    str r0, [r7, #16]
    ldr r0, =0xe000e100
    ldr r1, =0x00800000
    str r1, [r0]
    movs r4, #0
    movs r0, #0x77
    str r0, [r5]
    ldr r0, =0x020020a2
    str r0, [r5, #4]
1:  b 1b

.thumb_func
exchange:
    strb r0, [r4, #12]
    movs r2, #1
1:  ldr r1, [r4, #8]
    tst r1, r2
    beq 1b
    ldrb r0, [r4, #12]
    bx lr

.thumb_func
spi_irq:
    ldrb r0, [r4, #12]
    strb r0, [r7, #24]
    ldr r0, =0x1700
    str r0, [r4, #4]
    movs r0, #1
    strb r0, [r7, #3]
    bx lr

.thumb_func
i2c_irq:
    ldr r1, [r5, #24]
    movs r2, #16
    tst r1, r2
    beq check_stop
    str r2, [r5, #28]
    strb r2, [r7, #28]
check_stop:
    movs r2, #32
    tst r1, r2
    beq check_tc
    str r2, [r5, #28]
    cmp r4, #0
    beq page_write
    cmp r4, #3
    beq pointer_write
    strb r2, [r7, #31]
    bx lr
page_write:
    ldr r0, =0x020320a0
    str r0, [r5, #4]
    bx lr
pointer_write:
    /* A repeated START requires software end mode for the pointer byte. */
    ldr r0, =0x000120a0
    str r0, [r5, #4]
    bx lr
check_tc:
    movs r2, #64
    tst r1, r2
    beq check_tx
    ldr r0, =0x020224a0
    str r0, [r5, #4]
    bx lr
check_tx:
    movs r2, #2
    tst r1, r2
    beq check_rx
    movs r0, #8
    cmp r4, #1
    bne 1f
    movs r0, #85
1:  cmp r4, #2
    bne 2f
    movs r0, #102
2:  str r0, [r5, #40]
    adds r4, #1
    bx lr
check_rx:
    movs r2, #4
    tst r1, r2
    beq done
    ldr r0, [r5, #36]
    adds r1, r4, #0
    adds r1, #25
    strb r0, [r7, r1]
    adds r4, #1
done:
    bx lr
