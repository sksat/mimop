.syntax unified
.cpu cortex-m4
.thumb
.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.org (16 + 36) * 4
.word rx_irq + 1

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
    wait_set r5, 20, 2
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
.macro stream base, dr, offset, cr
    ldr r1, =\base
    put r1, 4, 4
    put r1, 8, \dr
    add r0, r6, #\offset
    str r0, [r1, #12]
    put r1, 0, \cr
.endm

.thumb_func
.global reset
reset:
    ldr r4, =0x40013000
    ldr r5, =0x40005400
    ldr r6, =0x20000000
    ldr r7, =0x40020000
    ldr r1, =0x40023800
    put r1, 48, 0x600001
    put r1, 64, 0x204000
    put r1, 68, 4096
    put r7, 24, 16
    put r7, 0, 256
    put r4, 0, 0x354
    put r7, 24, 0x100000
    frame 0
    frame 11
    frame 22
    frame 33
    put r7, 24, 16
    put r7, 24, 0x100000
    frame 128
    frame 0
    strb r0, [r6]
    frame 0
    strb r0, [r6, #1]
    frame 0
    strb r0, [r6, #2]
    put r7, 24, 16

    put r5, 4, 16
    put r5, 28, 80
    put r5, 32, 17
    address 160
    ldr r0, [r5, #24]
    send 0
    send 1
    send 2
    send 3
    send 4
    put r5, 0, 513
    stopped

    random_read
    put r5, 0, 1
    ldr r0, [r5, #24]
    put r5, 0, 513
    wait_set r5, 20, 64
    receive 3
    stopped

    random_read
    put r5, 0, 0xc01
    ldr r0, [r5, #24]
    put r5, 0, 0x801
    wait_set r5, 20, 4
    put r5, 0, 513
    receive 4
    receive 5
    stopped

    random_read
    ldr r0, [r5, #24]
    wait_set r5, 20, 64
    receive 6
    wait_set r5, 20, 4
    put r5, 0, 1
    receive 7
    wait_set r5, 20, 4
    put r5, 0, 513
    receive 8
    receive 9
    stopped

    ldr r1, =0xe000e104
    put r1, 0, 16
    ldr r2, =0x40003800
    put r2, 0, 0x354
    put r2, 4, 64
    put r2, 12, 77
1:  ldrb r0, [r6, #10]
    cmp r0, #0
    beq 1b
    put r7, 24, 0x100000
    put r6, 24, 128
    put r4, 4, 3
    stream 0x40026410, 0x4001300c, 12, 0x6000401
    stream 0x40026458, 0x4001300c, 24, 0x6000441
    ldr r1, =0x40026400
    wait_set r1, 0, 32
    put r7, 24, 16

    random_read
    stream 0x40026010, 0x40005410, 16, 0x2000401
    put r5, 4, 0x1810
    ldr r0, [r5, #24]
    ldr r1, =0x40026000
    wait_set r1, 0, 32
    put r5, 0, 513
    stopped
    put r6, 20, 99
1:  b 1b

.thumb_func
rx_irq:
    ldr r0, [r2, #12]
    strb r0, [r6, #10]
    bx lr
