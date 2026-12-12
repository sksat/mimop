.syntax unified
.cpu cortex-m0plus
.thumb
/* B1 has an external pull-up, so a press is the falling EXTI edge. */
.equ RCC_IOPENR, 0x40021034
.equ RCC_APBENR1, 0x4002103c
.equ GPIOA_MODER, 0x50000000
.equ GPIOA_AFRL, 0x50000020
.equ GPIOA_ODR, 0x50000014
.equ GPIOC_MODER, 0x50000800
.equ EXTI, 0x40021800
.equ USART2, 0x40004400
.equ NVIC_ISER, 0xe000e100
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.org 92
.word exti_irq + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_IOPENR
    movs r1, #5
    str r1, [r0]
    ldr r0, =RCC_APBENR1
    ldr r1, =0x20000
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =0xfffff30f
    ands r1, r2
    ldr r2, =0x4a0
    orrs r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    ldr r2, =0xffff00ff
    ands r1, r2
    ldr r2, =0x1100
    orrs r1, r2
    str r1, [r0]
    ldr r0, =GPIOC_MODER
    ldr r1, [r0]
    ldr r2, =0xf3ffffff
    ands r1, r2
    str r1, [r0]
    ldr r4, =USART2
    movs r1, #139
    str r1, [r4, #12]
    movs r1, #9
    str r1, [r4]
    ldr r0, =EXTI
    ldr r1, =0x200
    str r1, [r0, #0x6c]
    ldr r1, =0x2000
    str r1, [r0, #4]
    ldr r0, =0x40021880
    str r1, [r0]
    ldr r0, =NVIC_ISER
    movs r1, #128
    str r1, [r0]
sleep:
    wfi
    b sleep
.thumb_func
exti_irq:
    push {r4, r5, lr}
    ldr r0, =EXTI
    ldr r2, [r0, #0x10]
    ldr r3, [r0, #0x0c]
    str r2, [r0, #0x10]
    ldr r0, =GPIOA_ODR
    ldr r1, [r0]
    movs r0, #32
    eors r1, r0
    ldr r0, =GPIOA_ODR
    str r1, [r0]
    ldr r4, =USART2
    movs r5, #48
    cmp r2, #0
    beq send_fpr
    movs r5, #49
send_fpr:
    bl send
    movs r5, #48
    cmp r3, #0
    beq send_rpr
    movs r5, #49
send_rpr:
    bl send
    pop {r4, r5, pc}
.thumb_func
send:
    movs r0, #128
wait_tx:
    ldr r1, [r4, #0x1c]
    tst r1, r0
    beq wait_tx
    str r5, [r4, #0x28]
    bx lr
