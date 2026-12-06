.syntax unified
.cpu cortex-m4
.thumb

/* RM0383 §§6.3, 7.2, 8.4, 10.3, 19.6; PM0214 §§4.4, 4.5. */
.equ RCC_AHB1ENR, 0x40023830
.equ RCC_APB1ENR, 0x40023840
.equ RCC_APB2ENR, 0x40023844
.equ GPIOA_MODER, 0x40020000
.equ GPIOA_AFRL, 0x40020020
.equ GPIOA_BSRR, 0x40020018
.equ SYSCFG_EXTICR4, 0x40013814
.equ EXTI_IMR, 0x40013c00
.equ EXTI_FTSR, 0x40013c0c
.equ EXTI_PR, 0x40013c14
.equ USART2_SR, 0x40004400
.equ USART2_DR, 0x40004404
.equ USART2_BRR, 0x40004408
.equ USART2_CR1, 0x4000440c
.equ SYST_CSR, 0xe000e010
.equ SYST_RVR, 0xe000e014
.equ SYST_CVR, 0xe000e018
.equ NVIC_ISER1, 0xe000e104
.equ NVIC_IPR38, 0xe000e426
.equ NVIC_IPR40, 0xe000e428
.equ SHPR3_SYST, 0xe000ed23
.equ RELOAD, 4096
.equ K_SLOW, 4
.equ K_FAST, 1
.equ BRR_115200, 0x8b
.equ blink_divisor, 0x20000000
.equ blink_count, 0x20000004
.equ led_state, 0x20000008

.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.org 15 * 4
.word systick_isr + 1
.org (16 + 38) * 4
.word usart2_isr + 1
.org (16 + 40) * 4
.word exti15_10_isr + 1

.section .text, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHB1ENR
    movs r1, #5
    str r1, [r0]
    ldr r0, =RCC_APB1ENR
    ldr r1, =(1 << 17)
    str r1, [r0]
    ldr r0, =RCC_APB2ENR
    ldr r1, =(1 << 14)
    str r1, [r0]

    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =((3 << 10) | (15 << 4))
    bic r1, r1, r2
    ldr r2, =((1 << 10) | (10 << 4))
    orr r1, r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    bic r1, r1, #(255 << 8)
    orr r1, r1, #(0x77 << 8)
    str r1, [r0]

    ldr r0, =USART2_BRR
    movs r1, #BRR_115200
    str r1, [r0]
    ldr r0, =USART2_CR1
    ldr r1, =((1 << 13) | (1 << 5) | (1 << 3) | (1 << 2))
    str r1, [r0]

    /* PC13 is held high by the board until B1 is pressed (UM1724 §6.5). */
    ldr r0, =SYSCFG_EXTICR4
    movs r1, #(2 << 4)
    str r1, [r0]
    ldr r0, =EXTI_FTSR
    ldr r1, =(1 << 13)
    str r1, [r0]
    ldr r0, =EXTI_IMR
    str r1, [r0]

    /* USART2 precedes EXTI; SysTick has the lowest preemption priority. */
    ldr r0, =NVIC_IPR38
    movs r1, #0x40
    strb r1, [r0]
    ldr r0, =NVIC_IPR40
    movs r1, #0x80
    strb r1, [r0]
    ldr r0, =SHPR3_SYST
    movs r1, #0xc0
    strb r1, [r0]
    ldr r0, =NVIC_ISER1
    ldr r1, =((1 << 6) | (1 << 8))
    str r1, [r0]

    ldr r4, =USART2_SR
    ldr r5, =banner
1:
    ldrb r6, [r5], #1
    cbz r6, 2f
3:
    ldr r1, [r4]
    tst r1, #(1 << 7)
    beq 3b
    str r6, [r4, #(USART2_DR - USART2_SR)]
    b 1b
2:
    ldr r0, =SYST_RVR
    ldr r1, =(RELOAD - 1)
    str r1, [r0]
    ldr r0, =SYST_CVR
    movs r1, #0
    str r1, [r0]
    ldr r0, =SYST_CSR
    movs r1, #7
    str r1, [r0]
    ldr r0, =blink_divisor
    movs r1, #K_SLOW
    str r1, [r0]
4:
    wfi
    b 4b

.thumb_func
systick_isr:
    ldr r0, =blink_count
    ldr r1, [r0]
    adds r1, r1, #1
    ldr r2, =blink_divisor
    ldr r3, [r2]
    cmp r1, r3
    blo 1f
    movs r1, #0
    ldr r2, =led_state
    ldr r3, [r2]
    eors r3, r3, #1
    str r3, [r2]
    ldr r2, =GPIOA_BSRR
    cmp r3, #0
    ite eq
    moveq r3, #(1 << 21)
    movne r3, #(1 << 5)
    str r3, [r2]
1:
    str r1, [r0]
    bx lr

.thumb_func
usart2_isr:
    ldr r0, =USART2_SR
    ldr r1, [r0]
    tst r1, #(1 << 5)
    beq 2f
    ldr r2, [r0, #(USART2_DR - USART2_SR)]
1:
    ldr r1, [r0]
    tst r1, #(1 << 7)
    beq 1b
    str r2, [r0, #(USART2_DR - USART2_SR)]
2:
    bx lr

.thumb_func
exti15_10_isr:
    ldr r0, =EXTI_PR
    ldr r1, =(1 << 13)
    str r1, [r0]
    ldr r0, =blink_divisor
    movs r1, #K_FAST
    str r1, [r0]
    ldr r0, =USART2_SR
1:
    ldr r1, [r0]
    tst r1, #(1 << 7)
    beq 1b
    movs r1, #'B'
    str r1, [r0, #(USART2_DR - USART2_SR)]
    bx lr

.section .rodata
banner: .asciz "IRQ ready\r\n"
