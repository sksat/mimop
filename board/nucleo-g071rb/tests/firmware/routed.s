.syntax unified
.cpu cortex-m0plus
.thumb
.equ SPI1, 0x40013000
.equ I2C1, 0x40005400
.equ OUT, 0x20000000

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
    movs r1, #3
    str r1, [r0]
    ldr r1, =0x200000
    str r1, [r0, #8]
    ldr r1, =0x1000
    str r1, [r0, #12]

.macro exchange byte
    movs r0, #\byte
    strb r0, [r4, #12]
    movs r1, #1
1:  ldr r0, [r4, #8]
    tst r0, r1
    beq 1b
    ldrb r0, [r4, #12]
.endm
    ldr r3, [r7, #4]
    ldr r2, =0x50000400
    ldr r0, =0xfffffdff
    str r0, [r6]
    cmp r3, #2
    beq configured
    ldr r0, =0xffffa9ff
    str r0, [r6]
    ldr r0, =0xfffaffff
    str r0, [r2]
    ldr r0, =0x11100000
    movs r1, #0x11
    cmp r3, #1
    beq mux
    ldr r0, =0
    movs r1, #0x66
mux:
    str r0, [r6, #32]
    str r1, [r2, #36]
configured:
    ldr r0, =0x1700
    str r0, [r4, #4]
    ldr r0, =0x344
    str r0, [r4]
    select
    exchange 0
    exchange 11
    select
    exchange 128
    exchange 0
    strb r0, [r7]
    movs r0, #16
    str r0, [r6, #24]

    ldr r0, =0x1313
    str r0, [r5, #16]
    movs r0, #1
    str r0, [r5]
    ldr r0, =0x20220a0
    str r0, [r5, #4]
    wait_i2c 18
    movs r2, #16
    tst r1, r2
    bne nack
    put 0
    put 42
    stopf
    seek
    ldr r0, =0x20124a0
    str r0, [r5, #4]
    wait_i2c 4
    ldr r0, [r5, #36]
    b done
nack:
    movs r0, #1
done:
    strb r0, [r7, #1]
2:  b 2b
