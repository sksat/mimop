.syntax unified
.cpu cortex-m7
.thumb
.section .vectors,"a",%progbits
.word 0x20020000, reset
.macro put base, off, value
    ldr r0, =\value
    str r0, [\base, #\off]
.endm
.macro wait base, off, mask
1:  ldr r0, [\base, #\off]
    tst r0, #\mask
    beq 1b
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
    put r3, 0x50, 0x4000
    put r3, 0xf0, 4096
    put r3, 0xe8, 0x200000
    put r3, 0xe0, 3
    ldr r3, =0x58020000
    ldr r2, =0x58020400
    put r3, 32, 0x55550000
    put r3, 0, 0x200
    ldr r0, [r6, #4]
    cmp r0, #2
    beq transfer
    cmp r0, #1
    beq wrong
    put r2, 36, 0x44
    b modes
wrong:
    put r3, 32, 0x88850000
    put r2, 36, 0x66
modes:
    put r3, 0, 0xaa00
    put r2, 0, 0xa0000
    put r2, 4, 0x300
transfer:
    ldr r4, =0x40013000
    put r4, 8, 0x40000007
    put r4, 12, 0x20400000
    put r4, 4, 2
    put r4, 0, 1
.macro pair command, data
    movs r0, #\command
    strb r0, [r4, #32]
    movs r0, #\data
    strb r0, [r4, #32]
    put r4, 0, 513
    wait r4, 20, 8
    put r4, 24, 0x18
    ldrb r0, [r4, #48]
    ldrb r0, [r4, #48]
.endm
    pair 0, 11
    pair 128, 0
    strb r0, [r6]
    ldr r5, =0x40005400
    put r5, 16, 0x1313
    put r5, 0, 1
    put r5, 4, 0x20220a0
    wait r5, 24, 18
    tst r0, #16
    bne nack
    tx 0
    tx 42
    stop
    put r5, 4, 0x120a0
    tx 0
    wait r5, 24, 64
    put r5, 4, 0x20124a0
    wait r5, 24, 4
    ldrb r0, [r5, #36]
    b done
nack:
    movs r0, #1
done:
    strb r0, [r6, #1]
1:  b 1b
