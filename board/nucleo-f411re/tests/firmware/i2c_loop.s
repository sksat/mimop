.syntax unified
.cpu cortex-m4
.thumb

.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1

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

.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    movs r7, #0
    ldr r5, =0x40005400
    ldr r1, =0x40023800
    put r1, 64, 0x200000
    put r5, 4, 16
    put r5, 28, 80
    put r5, 32, 17
again:
    address 160
    ldr r0, [r5, #24]
    send 0
    strb r7, [r5, #16]
    wait_set r5, 20, 4
    put r5, 0, 513
    stopped
    random_read
    put r5, 0, 1
    ldr r0, [r5, #24]
    put r5, 0, 513
    wait_set r5, 20, 64
    ldr r3, [r5, #16]
    stopped
    mov r0, r3
    uxtb r1, r7
    cmp r0, r1
    bne failed
    adds r7, #1
    b again
failed:
    b failed
