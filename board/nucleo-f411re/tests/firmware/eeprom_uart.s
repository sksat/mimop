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
.thumb_func
.global reset
reset:
    ldr r4, =0x40004400
    ldr r5, =0x40005400
    ldr r1, =0x40023800
    put r1, 48, 3
    put r1, 64, 0x220000
    ldr r7, =0x40020000
    put r7, 0, 0xa0
    put r7, 32, 0x7700
    put r4, 8, 139
    put r4, 12, 0x2008
    ldr r2, =0x40020400
    put r2, 0, 0xa0000
    put r2, 36, 0x44
    put r5, 4, 16
    put r5, 28, 80
    put r5, 32, 17
    address 160
    ldr r0, [r5, #24]
    send 0
    send 42
    put r5, 0, 513
    stopped
    @ The save point at 10000 steps must fall between STOP and the random read.
    ldr r3, =15000
2:  subs r3, #1
    bne 2b
    random_read
    put r5, 0, 1
    ldr r0, [r5, #24]
    put r5, 0, 513
    wait_set r5, 20, 64
    ldr r3, [r5, #16]
    b print
nack:
    movs r3, #33
print:
.ifdef RELEASE_PINS
    @ Like HAL_I2C_DeInit: PB8/PB9 back to input after the device was used.
    put r2, 0, 0
.endif
    wait_set r4, 0, 128
    str r3, [r4, #4]
    wait_set r4, 0, 128
    put r4, 4, 10
done:
    b done
