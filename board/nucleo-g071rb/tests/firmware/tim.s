.syntax unified
.cpu cortex-m0plus
.thumb
/* PWM edges come from TIM3; TIM6 updates toggle LD4 in the IRQ handler. */
.equ RCC_IOPENR, 0x40021034
.equ RCC_APBENR1, 0x4002103c
.equ GPIOA_MODER, 0x50000000
.equ GPIOA_AFRL, 0x50000020
.equ GPIOA_ODR, 0x50000014
.equ TIM3, 0x40000400
.equ TIM6, 0x40001000
.equ NVIC_ISER, 0xe000e100
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.org 132
.word tim6_irq + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_IOPENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_APBENR1
    movs r1, #0x12
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =0xffffc3ff
    ands r1, r2
    ldr r2, =0x2400
    orrs r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    ldr r2, =0xf0ffffff
    ands r1, r2
    ldr r2, =0x1000000
    orrs r1, r2
    str r1, [r0]
    ldr r4, =TIM3
    movs r1, #19
    str r1, [r4, #0x2c]
    movs r1, #10
    str r1, [r4, #0x34]
    movs r1, #0x60
    str r1, [r4, #0x18]
    movs r1, #1
    str r1, [r4, #0x20]
    str r1, [r4]
    ldr r4, =TIM6
    movs r1, #127
    str r1, [r4, #0x2c]
    movs r1, #1
    str r1, [r4, #0x0c]
    ldr r0, =NVIC_ISER
    ldr r1, =0x20000
    str r1, [r0]
    movs r1, #1
    str r1, [r4]
sleep:
    wfi
    b sleep
.thumb_func
tim6_irq:
    ldr r0, =TIM6
    movs r1, #0
    str r1, [r0, #0x10]
    ldr r0, =GPIOA_ODR
    ldr r1, [r0]
    movs r2, #32
    eors r1, r2
    str r1, [r0]
    bx lr
