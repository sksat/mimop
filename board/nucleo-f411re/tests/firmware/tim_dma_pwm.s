.syntax unified
.cpu cortex-m4
.thumb
.equ RCC_AHB1ENR, 0x40023830
.equ RCC_APB1ENR, 0x40023840
.equ GPIOA_MODER, 0x40020000
.equ GPIOA_AFRL, 0x40020020
.equ TIM2, 0x40000000
.equ TIM_CR1, 0x00
.equ TIM_CR2, 0x04
.equ TIM_DIER, 0x0c
.equ TIM_EGR, 0x14
.equ TIM_CCMR1, 0x18
.equ TIM_CCER, 0x20
.equ TIM_PSC, 0x28
.equ TIM_ARR, 0x2c
.equ TIM_CCR1, 0x34
.equ TIM2_CCR1, 0x40000034
.equ DMA2_S6CR, 0x400260a0
.equ DMA2_S6NDTR, 0x400260a4
.equ DMA2_S6PAR, 0x400260a8
.equ DMA2_S6M0AR, 0x400260ac
.equ DUTY_TABLE, 0x20000000
.equ TIM_CR1_ARPE, 1 << 7
.equ TIM_CR1_CEN, 1
.equ TIM_CR2_MMS_UPDATE, 2 << 4
.equ TIM_DIER_UDE, 1 << 8
.equ TIM_CCMR1_OC1PE, 1 << 3
.equ TIM_CCMR1_OC1M_PWM1, 6 << 4
.equ TIM_CCER_CC1E, 1
.equ DMA_SxCR_EN, 1
.equ DMA_SxCR_CIRC, 1 << 8
.equ DMA_SxCR_MINC, 1 << 10
.equ DMA_SxCR_DIR_M2P, 1 << 6
.equ DMA_SxCR_PSIZE_32, 2 << 11
.equ DMA_SxCR_MSIZE_32, 2 << 13
.equ DMA_SxCR_CHSEL3, 3 << 25
.equ RCC_GPIOA, 1
.equ RCC_DMA1, 1 << 21
.equ RCC_TIM2, 1 << 0
.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.section .text, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHB1ENR
    ldr r1, =(RCC_GPIOA | RCC_DMA1)
    str r1, [r0]
    ldr r0, =RCC_APB1ENR
    ldr r1, =RCC_TIM2
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    bic r1, r1, #(3 << 10)
    orr r1, r1, #(2 << 10)
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    bic r1, r1, #(15 << 20)
    orr r1, r1, #(1 << 20)
    str r1, [r0]
    ldr r0, =DUTY_TABLE
    ldr r1, =2
    str r1, [r0]
    ldr r1, =4
    str r1, [r0, #4]
    ldr r1, =6
    str r1, [r0, #8]
    ldr r1, =8
    str r1, [r0, #12]
    ldr r0, =0x40026088
    ldr r1, =DMA_SxCR_CHSEL3 | DMA_SxCR_DIR_M2P | DMA_SxCR_CIRC | DMA_SxCR_MINC | DMA_SxCR_PSIZE_32 | DMA_SxCR_MSIZE_32
    str r1, [r0]
    movs r1, #4
    str r1, [r0, #4]
    ldr r1, =TIM2_CCR1
    str r1, [r0, #8]
    ldr r1, =DUTY_TABLE
    str r1, [r0, #12]
    ldr r0, =TIM2
    ldr r1, =TIM_CCMR1_OC1PE | TIM_CCMR1_OC1M_PWM1
    str r1, [r0, #TIM_CCMR1]
    movs r1, #1
    str r1, [r0, #TIM_PSC]
    movs r1, #9
    str r1, [r0, #TIM_ARR]
    movs r1, #1
    str r1, [r0, #TIM_CCR1]
    ldr r1, =TIM_CCER_CC1E
    str r1, [r0, #TIM_CCER]
    ldr r1, =TIM_CR1_ARPE
    str r1, [r0, #TIM_CR1]
    ldr r1, =TIM_CR2_MMS_UPDATE
    str r1, [r0, #TIM_CR2]
    ldr r1, =(TIM_DIER_UDE | (1 << 9))
    str r1, [r0, #TIM_DIER]
    ldr r1, =TIM_CR1_ARPE | TIM_CR1_CEN
    str r1, [r0, #TIM_CR1]
    ldr r0, =0x40026088
    ldr r1, [r0]
    orr r1, r1, #DMA_SxCR_EN
    str r1, [r0]
1:  b 1b
    b 1b
