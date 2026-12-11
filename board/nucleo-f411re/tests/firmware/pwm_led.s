.syntax unified
.cpu cortex-m4
.thumb
.equ RCC_AHB1ENR, 0x40023830
.equ RCC_APB1ENR, 0x40023840
.equ GPIOA_MODER, 0x40020000
.equ GPIOA_AFRL, 0x40020020
.equ TIM2, 0x40000000
.equ NVIC_ISER0, 0xe000e100
.equ duty, 0x20000000

.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.org (16 + 28) * 4
.word tim2_isr + 1

.section .text, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHB1ENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_APB1ENR
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    bic r1, r1, #(15 << 20)
    orr r1, r1, #(1 << 20)
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    bic r1, r1, #(3 << 10)
    orr r1, r1, #(2 << 10)
    str r1, [r0]
    ldr r0, =TIM2
    movs r1, #3
    str r1, [r0, #40]
    movs r1, #15
    str r1, [r0, #44]
    movs r1, #2
    str r1, [r0, #52]
    ldr r2, =duty
    str r1, [r2]
    movs r1, #104
    str r1, [r0, #24]
    movs r1, #1
    str r1, [r0, #20]
    movs r1, #0
    str r1, [r0, #16]
    movs r1, #1
    str r1, [r0, #32]
    str r1, [r0, #12]
    str r1, [r0, #0]
    ldr r0, =NVIC_ISER0
    ldr r1, =(1 << 28)
    str r1, [r0]
1:
    wfi
    b 1b

.thumb_func
tim2_isr:
    ldr r0, =TIM2
    movs r1, #0
    str r1, [r0, #16]
    ldr r2, =duty
    ldr r1, [r2]
    adds r1, r1, #2
    cmp r1, #14
    blo 1f
    movs r1, #2
1:
    str r1, [r2]
    str r1, [r0, #52]
    bx lr
