.syntax unified
.cpu cortex-m0plus
.thumb
.equ RCC_IOPENR, 0x40021034
.equ RCC_APBENR1, 0x4002103c
.equ RCC_AHBENR, 0x40021038
.equ GPIOA_MODER, 0x50000000
.equ GPIOA_AFRL, 0x50000020
.equ TIM3, 0x40000400
.equ DMA1, 0x40020000
.equ DMAMUX, 0x40020800
.equ TIM_CR1, 0x00
.equ TIM_CR2, 0x04
.equ TIM_DIER, 0x0c
.equ TIM_CCMR1, 0x18
.equ TIM_CCER, 0x20
.equ TIM_PSC, 0x28
.equ TIM_ARR, 0x2c
.equ TIM_CCR1, 0x34
.equ SRAM_TABLE, 0x20000020
.equ DMA_CCR1, 0x08
.equ DMA_CNDTR1, 0x0c
.equ DMA_CPAR1, 0x10
.equ DMA_CMAR1, 0x14
.equ TIM_DIER_UDE, 1 << 8
.equ TIM_CCMR1_OC1PE, 1 << 3
.equ TIM_CCMR1_OC1M_PWM1, 6 << 4
.equ TIM_CCER_CC1E, 1
.equ DMA_CCR_EN, 1
.equ DMA_CCR_DIR, 1 << 4
.equ DMA_CCR_CIRC, 1 << 5
.equ DMA_CCR_MINC, 1 << 7
.equ DMA_CCR_PSIZE16, 1 << 8
.equ DMA_CCR_MSIZE16, 1 << 10
.equ DMA_REQUEST_TIM3_UP, 37
.section .vectors,"a",%progbits
.word 0x20009000, reset + 1
.section .text.reset,"ax",%progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_IOPENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_APBENR1
    movs r1, #2
    str r1, [r0]
    ldr r0, =RCC_AHBENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =0xffffcfff
    ands r1, r2
    ldr r2, =0x2000
    orrs r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    ldr r2, =0xf0ffffff
    ands r1, r2
    ldr r2, =0x1000000
    orrs r1, r2
    str r1, [r0]
    ldr r0, =SRAM_TABLE
    movs r1, #4
    strh r1, [r0]
    movs r1, #8
    strh r1, [r0, #2]
    movs r1, #12
    strh r1, [r0, #4]
    movs r1, #16
    strh r1, [r0, #6]
    ldr r0, =DMAMUX
    ldr r1, =DMA_REQUEST_TIM3_UP
    str r1, [r0]
    ldr r0, =DMA1
    ldr r1, =TIM3 + TIM_CCR1
    str r1, [r0, #16]
    ldr r1, =SRAM_TABLE
    str r1, [r0, #20]
    movs r1, #4
    str r1, [r0, #12]
    ldr r1, =(DMA_CCR_EN | DMA_CCR_DIR | DMA_CCR_CIRC | DMA_CCR_MINC | DMA_CCR_PSIZE16 | DMA_CCR_MSIZE16)
    str r1, [r0, #8]
    ldr r4, =TIM3
    movs r1, #0
    str r1, [r4, #TIM_PSC]
    movs r1, #19
    str r1, [r4, #TIM_ARR]
    movs r1, #4
    str r1, [r4, #TIM_CCR1]
    ldr r1, =(TIM_CCMR1_OC1PE | TIM_CCMR1_OC1M_PWM1)
    str r1, [r4, #TIM_CCMR1]
    movs r1, #TIM_CCER_CC1E
    str r1, [r4, #TIM_CCER]
    ldr r1, =TIM_DIER_UDE
    str r1, [r4, #TIM_DIER]
    movs r1, #1
    str r1, [r4, #TIM_CR1]
1:  wfi
    b 1b
