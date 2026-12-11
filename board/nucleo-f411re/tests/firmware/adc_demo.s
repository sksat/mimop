.syntax unified
.cpu cortex-m4
.thumb
.equ RCC_AHB1ENR, 0x40023830
.equ RCC_APB1ENR, 0x40023840
.equ RCC_APB2ENR, 0x40023844
.equ GPIOA_MODER, 0x40020000
.equ GPIOA_AFRL, 0x40020020
.equ USART2_SR, 0x40004400
.equ USART2_DR, 0x40004404
.equ USART2_BRR, 0x40004408
.equ USART2_CR1, 0x4000440c
.equ ADC_SR, 0x40012000
.equ ADC_CR1, 0x40012004
.equ ADC_CR2, 0x40012008
.equ ADC_SQR1, 0x4001202c
.equ ADC_SQR3, 0x40012034
.equ ADC_DR, 0x4001204c
.equ ADC_CCR, 0x40012304
.equ DMA2_LISR, 0x40026400
.equ DMA2_S0CR, 0x40026410
.equ samples, 0x20000000
.equ single, 0x20000010
.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.section .text, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHB1ENR
    ldr r1, =((1 << 22) | 1)
    str r1, [r0]
    ldr r0, =RCC_APB1ENR
    ldr r1, =(1 << 17)
    str r1, [r0]
    ldr r0, =RCC_APB2ENR
    ldr r1, =(1 << 8)
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =((3 << 0) | (3 << 2) | (3 << 8))
    orr r1, r1, r2
    bic r1, r1, #(3 << 4)
    orr r1, r1, #(2 << 4)
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    bic r1, r1, #(15 << 8)
    orr r1, r1, #(7 << 8)
    str r1, [r0]
    ldr r0, =USART2_BRR
    movs r1, #10
    str r1, [r0]
    ldr r0, =USART2_CR1
    ldr r1, =((1 << 13) | (1 << 3))
    str r1, [r0]
    ldr r0, =ADC_CCR
    ldr r1, =(1 << 23)
    str r1, [r0]
    ldr r0, =DMA2_S0CR
    movs r1, #3
    str r1, [r0, #4]
    ldr r1, =ADC_DR
    str r1, [r0, #8]
    ldr r1, =samples
    str r1, [r0, #12]
    ldr r1, =((1 << 8) | (1 << 10) | (1 << 11) | 1)
    str r1, [r0]
    ldr r0, =ADC_SQR1
    ldr r1, =(2 << 20)
    str r1, [r0]
    ldr r0, =ADC_SQR3
    ldr r1, =((17 << 10) | (1 << 5))
    str r1, [r0]
    ldr r0, =ADC_CR1
    movs r1, #(1 << 8)
    str r1, [r0]
    ldr r0, =ADC_CR2
    ldr r1, =((1 << 9) | (1 << 8) | 2 | 1)
    str r1, [r0]
    ldr r1, =((1 << 30) | (1 << 9) | (1 << 8) | 2 | 1)
    str r1, [r0]
1:
    ldr r0, =DMA2_LISR
    ldr r1, [r0]
    tst r1, #(1 << 5)
    beq 1b
    ldr r0, =ADC_CR2
    movs r1, #0
    str r1, [r0]
    ldr r0, =DMA2_S0CR
    ldr r1, [r0]
    bic r1, r1, #1
    str r1, [r0]
    ldr r0, =ADC_SQR1
    movs r1, #0
    str r1, [r0]
    ldr r0, =ADC_SQR3
    movs r1, #4
    str r1, [r0]
    ldr r0, =ADC_CR1
    movs r1, #0
    str r1, [r0]
    ldr r0, =ADC_CR2
    ldr r1, =((1 << 10) | 1)
    str r1, [r0]
    ldr r1, =((1 << 30) | (1 << 10) | 1)
    str r1, [r0]
2:
    ldr r0, =ADC_SR
    ldr r1, [r0]
    tst r1, #2
    beq 2b
    ldr r0, =ADC_DR
    ldr r1, [r0]
    ldr r0, =single
    str r1, [r0]
    ldr r0, =(samples + 6)
    strh r1, [r0]
    ldr r4, =samples
    movs r5, #4
3:
    ldrh r0, [r4]
    bl hex4
    adds r4, #2
    movs r1, #32
    bl putc
    subs r5, #1
    bne 3b
4:
    wfi
    b 4b
.thumb_func
hex4:
    push {r4-r7,lr}
    mov r6, r0
    movs r7, #4
5:
    lsrs r1, r6, #12
    and r1, r1, #15
    cmp r1, #10
    blt 6f
    adds r1, #55
    b 7f
6:
    adds r1, #48
7:
    bl putc
    lsls r6, r6, #4
    subs r7, #1
    bne 5b
    pop {r4-r7,pc}
.thumb_func
putc:
    ldr r0, =USART2_SR
8:
    ldr r2, [r0]
    tst r2, #(1 << 7)
    beq 8b
    ldr r0, =USART2_DR
    str r1, [r0]
    bx lr
