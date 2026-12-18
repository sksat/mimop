.include "common.inc"
.equ SPI, 0x40013000
.equ I2C, 0x40005400
.equ DMA, 0x40020000
.equ result, 0x20000000
vector 35, spi_irq

.macro exchange byte
    movs r0, #\byte
    strb r0, [r4, #12]
1:  ldr r0, [r4, #8]
    tst r0, #1
    beq 1b
    ldrb r0, [r4, #12]
.endm
.macro wait_i2c mask
1:  ldr r0, [r5, #24]
    tst r0, #\mask
    beq 1b
.endm
.macro queue byte
    wait_i2c 1
    movs r0, #\byte
    strb r0, [r5, #40]
.endm
.macro point
    write I2C+40, 16
    write I2C+4, 0x120a0
    wait_i2c 64
.endm
.macro channel offset, peripheral, memory, flags
    write DMA+\offset+4, 4
    write DMA+\offset+8, \peripheral
    write DMA+\offset+12, \memory
    write DMA+\offset, \flags
.endm
start
    ldr r4, =SPI
    ldr r5, =I2C
    ldr r6, =result
    write RCC+0x4c, 1
    write RCC+0x60, 4096
    write RCC+0x58, 0x200000
    write GPIOA+24, 16
    write GPIOA, 0xabfffdff
    write SPI+4, 0x1700
    write SPI, 0x344
    write GPIOA+40, 16
    exchange 4
    exchange 17
    exchange 34
    exchange 51
    write GPIOA+24, 16
    write GPIOA+40, 16
    exchange 132
    exchange 0
    strb r0, [r6]
    exchange 0
    strb r0, [r6,#1]
    exchange 0
    strb r0, [r6,#2]
    write GPIOA+24, 16

    write I2C+16, 0x1313
    write I2C, 1
    write I2C+40, 16
    write I2C+4, 0x20520a0
    queue 0x55
    queue 0x66
    queue 0x77
    queue 0x88
    wait_i2c 32
    write I2C+28, 32
    point
    write I2C+4, 0x424a0
    .irp pos,4,5,6,7
    wait_i2c 4
    ldrb r0,[r5,#36]
    strb r0,[r6,#\pos]
    .endr
    wait_i2c 64
    write I2C+4, 0x4000
    wait_i2c 32
    write I2C+28, 32

    write GPIOA+40, 16
    exchange 132
    write ISER+4, 8
    write SPI+4, 0x1740
    movs r0,#0
    strb r0,[r4,#12]
2:  ldr r0,[r6,#8]
    cbz r0, 3f
    b 4f
3:  b 2b
4:  write GPIOA+24, 16
    write GPIOA+40, 16
    write RCC+0x48, 1
    write DMA+0xa8, 0x3000110
    write SPI+4, 0x1703
    channel 0x1c, SPI+12, result+12, 0x81
    channel 0x30, SPI+12, command, 0x91
    ldr r1, =DMA+0x20
5:  ldr r0,[r1]
    cmp r0,#0
    bne 5b
    write GPIOA+24, 16
    point
    channel 0x80, I2C+36, result+16, 0x81
    write I2C, 0x8001
    write I2C+4, 0x20424a0
    wait_i2c 32
    write result+20, 1
6:  b 6b
.thumb_func
spi_irq:
    ldrb r0,[r4,#12]
    str r0,[r6,#8]
    write SPI+4, 0x1700
    bx lr
command:
    .byte 132,0,0,0
