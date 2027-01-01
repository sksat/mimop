.syntax unified
.cpu cortex-m4
.thumb

.section .vectors, "a", %progbits
.word 0x20040000
.word reset + 1

.section .text
.thumb_func
reset:
    ldr r0, =0x20000000
    ldr r1, =0x6c6c6548
    str r1, [r0]
    ldr r1, =0x7266206f
    str r1, [r0, #4]
    ldr r1, =0x44206d6f
    str r1, [r0, #8]
    ldr r1, =0x6c676e6f
    str r1, [r0, #12]
    ldr r1, =0x0a0d2165
    str r1, [r0, #16]
    ldr r0, =0x4000250c
    movs r1, #9
    str r1, [r0]
    ldr r0, =0x40002524
    ldr r1, =0x01d60000
    str r1, [r0]
    ldr r0, =0x40002500
    movs r1, #8
    str r1, [r0]
    ldr r0, =0x40002544
    ldr r1, =0x20000000
    str r1, [r0]
    ldr r0, =0x40002548
    movs r1, #20
    str r1, [r0]
    ldr r0, =0x40002008
    movs r1, #1
    str r1, [r0]
wait_for_tx:
    ldr r0, =0x40002120
    ldr r1, [r0]
    cmp r1, #0
    beq wait_for_tx
done:
    b done
