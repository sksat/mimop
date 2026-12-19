.include "common.inc"
.equ ADC1, 0x40012400
.equ DMA1_CH1, 0x40020008
.equ TIM3, 0x40000400
.equ SAMPLES, 0x20000000
.equ ADC_CR1_SCAN, 1 << 8
.equ ADC_CR2_ADON, 1 << 0
.equ ADC_CR2_DMA_ON, 1 << 8
.equ ADC_CR2_EXTTRIG, 1 << 20
.equ ADC_CR2_EXTSEL_TIM3_TRGO, 4 << 17
.equ TIM_CR1_ARPE_CEN, (1 << 7) | 1
.equ TIM_CR2_MMS_UPDATE, 2 << 4
.equ TIM_EGR_UG, 1
.equ DMA_CCR_EN_CIRC_MINC_16, 1 | (1 << 5) | (1 << 7) | (1 << 10) | (1 << 8)
.text
.global reset
.thumb_func
reset:
    setup 16, 0, 0
    ldr r0, =RCC
    movs r1, #1
    str r1, [r0, #0x14]
    ldr r1, [r0, #0x18]
    orr r1, r1, #(1 << 9)
    str r1, [r0, #0x18]
    ldr r1, =(1 << 1)
    str r1, [r0, #0x1c]
    @ PA0, PA1 and PA4 analog (CNF/MODE = 0000) for channels 0, 1 and 4.
    ldr r0, =GPIOA
    ldr r1, =0x44404400
    str r1, [r0]
    ldr r5, =ADC1
    movs r1, #1
    str r1, [r5, #8]
    movs r1, #9
    str r1, [r5, #8]
1:  ldr r1, [r5, #8]
    tst r1, #8
    bne 1b
    movs r1, #5
    str r1, [r5, #8]
2:  ldr r1, [r5, #8]
    tst r1, #4
    bne 2b
    ldr r0, =DMA1_CH1
    ldr r1, =DMA_CCR_EN_CIRC_MINC_16
    bic r1, r1, #1
    str r1, [r0]
    movs r1, #6
    str r1, [r0, #4]
    ldr r1, =ADC1+0x4c
    str r1, [r0, #8]
    ldr r1, =SAMPLES
    str r1, [r0, #12]
    ldr r0, =ADC1
    ldr r1, =(2 << 20)
    str r1, [r0, #0x2c]
    ldr r1, =((0 << 0) | (1 << 5) | (4 << 10))
    str r1, [r0, #0x34]
    ldr r1, =ADC_CR1_SCAN
    str r1, [r0, #4]
    ldr r1, =ADC_CR2_ADON | ADC_CR2_DMA_ON | ADC_CR2_EXTTRIG | ADC_CR2_EXTSEL_TIM3_TRGO
    str r1, [r0, #8]
    ldr r0, =TIM3
    movs r1, #99
    str r1, [r0, #0x2c]
    ldr r1, =TIM_CR2_MMS_UPDATE
    str r1, [r0, #4]
    @ UG is an update event, so with MMS = update it also fires TRGO.
    ldr r1, =TIM_EGR_UG
    str r1, [r0, #0x14]
    ldr r1, =TIM_CR1_ARPE_CEN
    str r1, [r0]
    ldr r0, =DMA1_CH1
    ldr r1, =DMA_CCR_EN_CIRC_MINC_16
    str r1, [r0]
1:  b 1b
    b 1b
