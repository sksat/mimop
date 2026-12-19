.include "common.inc"
.equ TIM2, 0x40000000
.equ DMA1_CH2, 0x4002001c
.equ CCR1, 0x34
.equ DUTY_TABLE, 0x20000000
.equ TIM_CR1_ARPE_CEN, (1 << 7) | 1
.equ TIM_CR2_MMS_UPDATE, 2 << 4
.equ TIM_DIER_UDE, 1 << 8
.equ TIM_CCMR1_PWM1_PRELOAD, (6 << 4) | (1 << 3)
.equ TIM_CCER_CC1E, 1
.equ DMA_CCR_EN_CIRC_MINC_32, 1 | (1 << 4) | (1 << 5) | (1 << 7) | (2 << 10) | (2 << 8)
.org (16+28)*4
.text
.global reset
.thumb_func
reset:
    setup 16, 0, 0
    ldr r0, =RCC
    movs r1, #1
    str r1, [r0, #0x14]
    str r1, [r0, #0x1c]
    ldr r0, =GPIOA
    ldr r1, =0x4444444a
    str r1, [r0]
    ldr r0, =DUTY_TABLE
    movs r1, #2
    str r1, [r0]
    movs r1, #4
    str r1, [r0, #4]
    movs r1, #6
    str r1, [r0, #8]
    movs r1, #8
    str r1, [r0, #12]
    ldr r0, =DMA1_CH2
    ldr r1, =DMA_CCR_EN_CIRC_MINC_32
    bic r1, r1, #1
    str r1, [r0]
    movs r1, #4
    str r1, [r0, #4]
    ldr r1, =TIM2+CCR1
    str r1, [r0, #8]
    ldr r1, =DUTY_TABLE
    str r1, [r0, #12]
    ldr r0, =TIM2
    ldr r1, =TIM_CCMR1_PWM1_PRELOAD
    str r1, [r0, #0x18]
    movs r1, #1
    str r1, [r0, #0x28]
    movs r1, #9
    str r1, [r0, #0x2c]
    movs r1, #1
    str r1, [r0, #CCR1]
    str r1, [r0, #0x20]
    ldr r1, =TIM_CR1_ARPE_CEN
    str r1, [r0]
    ldr r1, =TIM_CR2_MMS_UPDATE
    str r1, [r0, #4]
    ldr r1, =TIM_DIER_UDE
    str r1, [r0, #0x0c]
    movs r1, #1
    str r1, [r0, #0x14]
    ldr r0, =DMA1_CH2
    ldr r1, =DMA_CCR_EN_CIRC_MINC_32
    str r1, [r0]
1:  b 1b
    b 1b
