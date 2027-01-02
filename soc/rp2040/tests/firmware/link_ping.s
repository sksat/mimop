@ Drives GP2 and waits until GP3 follows. Another board makes the connection.
@ After ten round trips, prints "10 round trips" on UART0.
.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr  r1, =0x40014000      @ IO_BANK0
    movs r0, #5               @ SIO
    str  r0, [r1, #0x14]      @ GPIO2_CTRL
    str  r0, [r1, #0x1c]      @ GPIO3_CTRL
    ldr  r7, =0xd0000000      @ SIO
    movs r4, #1 << 2
    movs r5, #1 << 3
    str  r4, [r7, #0x24]      @ GPIO_OE_SET

    movs r6, #10
round:
    str  r4, [r7, #0x14]      @ GPIO_OUT_SET
1:  ldr  r0, [r7, #0x04]      @ GPIO_IN
    tst  r0, r5
    beq  1b
    str  r4, [r7, #0x18]      @ GPIO_OUT_CLR
2:  ldr  r0, [r7, #0x04]
    tst  r0, r5
    bne  2b
    subs r6, #1
    bne  round

    ldr  r1, =0x40034000      @ UART0
    movs r0, #26
    str  r0, [r1, #0x24]      @ IBRD
    movs r0, #0x70
    str  r0, [r1, #0x2c]      @ LCR_H: 8N1, FIFO
    ldr  r0, =0x301
    str  r0, [r1, #0x30]      @ CR
    ldr  r2, =message
3:  ldrb r0, [r2]
    adds r2, #1
    cmp  r0, #0
    beq  4f
    str  r0, [r1]
    b    3b
4:  wfi
    b    4b

.align 2
message:
    .asciz "10 round trips\n"
