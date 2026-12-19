@ TIM3_CH3 PWM on PB0 (LD1) whose CCR3 is reloaded from a duty table by the
@ TIM3 update DMA request (DMAMUX1 id 27, RM0433 Table 121) on DMA1 stream 1.
.include "common.inc"
.equ RCC_AHB1ENR, RCC + 0xd8
.equ RCC_AHB4ENR, RCC + 0xe0
.equ RCC_APB1LENR, RCC + 0xe8
.equ GPIOB_MODER, GPIOB + 0x00
.equ GPIOB_AFRL, GPIOB + 0x20
.equ TIM3, 0x40000400
.equ TIM3_CR1, TIM3 + 0x00
.equ TIM3_DIER, TIM3 + 0x0c
.equ TIM3_CCMR2, TIM3 + 0x1c
.equ TIM3_CCER, TIM3 + 0x20
.equ TIM3_ARR, TIM3 + 0x2c
.equ TIM3_CCR3, TIM3 + 0x3c
.equ DMA1_S1CR, 0x40020000 + 0x10 + 0x18
.equ DMA1_S1NDTR, DMA1_S1CR + 0x04
.equ DMA1_S1PAR, DMA1_S1CR + 0x08
.equ DMA1_S1M0AR, DMA1_S1CR + 0x0c
.equ DMAMUX1_C1CR, 0x40020800 + 0x04
.equ DMAMUX_TIM3_UP, 27
.equ DMA_SxCR_EN, 1
.equ DMA_SxCR_DIR_M2P, 1 << 6
.equ DMA_SxCR_CIRC, 1 << 8
.equ DMA_SxCR_MINC, 1 << 10
.equ DMA_SxCR_PSIZE16, 1 << 11
.equ DMA_SxCR_MSIZE16, 1 << 13
.equ TIM_DIER_UDE, 1 << 8
.equ TIM_CCMR2_OC3PE, 1 << 3
.equ TIM_CCMR2_OC3M_PWM1, 6 << 4
.equ TIM_CCER_CC3E, 1 << 8
.equ TIM_CR1_CEN, 1
.equ GPIO_AF2_TIM3, 2
.equ TABLE, 0x24000020

.macro write addr, value
    ldr r0, =\addr
    ldr r1, =\value
    str r1, [r0]
.endm

    write RCC_AHB1ENR, 1
    write RCC_AHB4ENR, 2
    write RCC_APB1LENR, 2
    ldr r0, =GPIOB_MODER
    ldr r1, [r0]
    bic r1, #3
    orr r1, #2
    str r1, [r0]
    write GPIOB_AFRL, GPIO_AF2_TIM3
    ldr r0, =TABLE
    ldr r1, =duty
    ldm r1, {r2, r3}
    stm r0, {r2, r3}
    write DMAMUX1_C1CR, DMAMUX_TIM3_UP
    write DMA1_S1NDTR, 4
    write DMA1_S1PAR, TIM3_CCR3
    write DMA1_S1M0AR, TABLE
    write DMA1_S1CR, (DMA_SxCR_DIR_M2P | DMA_SxCR_CIRC | DMA_SxCR_MINC | DMA_SxCR_PSIZE16 | DMA_SxCR_MSIZE16 | DMA_SxCR_EN)
    write TIM3_ARR, 19
    write TIM3_CCR3, 4
    write TIM3_CCMR2, (TIM_CCMR2_OC3PE | TIM_CCMR2_OC3M_PWM1)
    write TIM3_CCER, TIM_CCER_CC3E
    write TIM3_DIER, TIM_DIER_UDE
    write TIM3_CR1, TIM_CR1_CEN
    idle

.align 2
duty:
    .hword 4, 8, 12, 16
