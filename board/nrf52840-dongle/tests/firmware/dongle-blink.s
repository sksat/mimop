.syntax unified
.cpu cortex-m4
.thumb

.section .vectors, "a", %progbits
.word 0x20040000
.word reset + 1

.section .text
.thumb_func
reset:
    ldr r0, =0x50000518
    movs r1, #0x40
    str r1, [r0]
    ldr r0, =0x5000050c
    str r1, [r0]
    ldr r4, =0xe000e010
    ldr r1, =0x007a11ff
    str r1, [r4, #4]
    movs r1, #0
    str r1, [r4, #8]
    movs r1, #5
    str r1, [r4]
    movs r8, #0
    movs r9, #0
loop:
    ldr r1, [r4]
    ldr r2, =0x10000
    tst r1, r2
    beq loop
    adds r8, #1
    cmp r8, #4
    blo loop
    movs r8, #0
    eor r9, r9, #1
    cmp r9, #0
    bne led_off
    ldr r0, =0x5000050c
    b write_led
led_off:
    ldr r0, =0x50000508
write_led:
    movs r1, #0x40
    str r1, [r0]
    b loop
