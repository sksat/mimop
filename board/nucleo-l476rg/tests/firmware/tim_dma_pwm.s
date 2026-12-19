.syntax unified
.cpu cortex-m4
.thumb
.equ RCC, 0x40021000
.equ GPIOA, 0x48000000
.equ TIM3, 0x40014400
.equ DMA1, 0x40020000
.equ TIM_DIER_UDE, 1 << 8
.equ TIM_CCMR1_OC1PE, 1 << 3
.equ TIM_CCMR1_OC1M_PWM1, 6 << 4
.equ TIM_BDTR_MOE, 1 << 15
.equ DMA_CCR_EN, 1
.equ DMA_CCR_DIR, 1 << 4
.equ DMA_CCR_CIRC, 1 << 5
.equ DMA_CCR_MINC, 1 << 7
.equ DMA_CCR_PSIZE16, 1 << 8
.equ DMA_CCR_MSIZE16, 1 << 10
.equ DMA1_CH3_TIM16_UP, 4
.equ DMA1_CSELR_C3S_TIM16_UP, DMA1_CH3_TIM16_UP << 8
.equ SRAM_TABLE, 0x20000020
.include "common.inc"
start
    write RCC+0x48, 1
    write RCC+0x4c, 1
    write RCC+0x60, (1 << 17)
    write GPIOA, 0xffffefff
    write GPIOA+0x20, 0x0e000000
    ldr r0, =SRAM_TABLE
    movs r1, #4
    strh r1, [r0]
    movs r1, #8
    strh r1, [r0, #2]
    movs r1, #12
    strh r1, [r0, #4]
    movs r1, #16
    strh r1, [r0, #6]
    write DMA1+0xa8, DMA1_CSELR_C3S_TIM16_UP
    write DMA1+0x38, TIM3+0x34
    write DMA1+0x3c, SRAM_TABLE
    write DMA1+0x34, 4
    write DMA1+0x30, (DMA_CCR_EN | DMA_CCR_DIR | DMA_CCR_CIRC | DMA_CCR_MINC | DMA_CCR_PSIZE16 | DMA_CCR_MSIZE16)
    write TIM3+0x28, 0
    write TIM3+0x2c, 19
    write TIM3+0x34, 4
    write TIM3+0x18, (TIM_CCMR1_OC1PE | TIM_CCMR1_OC1M_PWM1)
    write TIM3+0x20, 1
    write TIM3+0x44, TIM_BDTR_MOE
    write TIM3+0x0c, TIM_DIER_UDE
    write TIM3, 1
    idle
