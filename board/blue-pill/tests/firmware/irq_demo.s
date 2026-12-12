.include "common.inc"
.org (16 + 6) * 4
.word exti0_isr
.org (16 + 37) * 4
.word usart1_isr
.text
.global reset
.thumb_func
reset:
    setup 69, 0x202c, 1
    movs r1, #1
    str r1, [r0, #16] @ select pull-up before enabling PA0 input bias
    ldr r2, =0x44444448
    str r2, [r0]
    ldr r0, =0x40010008 @ AFIO_EXTICR1
    movs r2, #0
    str r2, [r0]
    ldr r0, =0x40010400
    str r1, [r0, #12]
    str r1, [r0]
    ldr r0, =0xe000e100
    movs r1, #(1 << 6)
    str r1, [r0]
    movs r1, #(1 << 5)
    str r1, [r0, #4]
idle:
    wfi
    b idle

.thumb_func
usart1_isr:
    ldr r0, =USART1
    ldr r2, [r0, #4]
wait_txe:
    ldr r1, [r0]
    tst r1, #(1 << 7)
    beq wait_txe
    str r2, [r0, #4]
    bx lr

.thumb_func
exti0_isr:
    ldr r0, =0x40010414
    movs r1, #1
    str r1, [r0]
    toggle
    bx lr
