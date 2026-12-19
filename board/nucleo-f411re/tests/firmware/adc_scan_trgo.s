.syntax unified
.cpu cortex-m4
.thumb
.equ RCC_AHB1ENR, 0x40023830
.equ RCC_APB1ENR, 0x40023840
.equ RCC_APB2ENR, 0x40023844
.equ ADC1, 0x40012000
.equ ADC_CR1, 0x04
.equ ADC_CR2, 0x08
.equ ADC_SQR1, 0x2c
.equ ADC_SQR3, 0x34
.equ ADC_DR, 0x4001204c
.equ ADC_CCR, 0x40012304
.equ DMA2_S0CR, 0x40026410
.equ DMA2_S0NDTR, 0x40026414
.equ DMA2_S0PAR, 0x40026418
.equ DMA2_S0M0AR, 0x4002641c
.equ TIM2, 0x40000000
.equ TIM_CR1, 0x00
.equ TIM_CR2, 0x04
.equ TIM_DIER, 0x0c
.equ TIM_EGR, 0x14
.equ TIM_PSC, 0x28
.equ TIM_ARR, 0x2c
.equ SAMPLES, 0x20000000
.equ ADC_CR1_SCAN, 1 << 8
.equ ADC_CR2_ADON, 1
.equ ADC_CR2_DMA_DDS, (1 << 9) | (1 << 8)
.equ ADC_CR2_EXTEN_RISING, 1 << 28
.equ ADC_CR2_EXTSEL_TIM2_TRGO, 6 << 24
.equ TIM_CR1_ARPE_CEN, (1 << 7) | 1
.equ TIM_CR2_MMS_UPDATE, 2 << 4
.equ DMA_SxCR_CIRC_MINC_16, (1 << 8) | (1 << 10) | (1 << 11) | (1 << 13)
.equ DMA_SxCR_EN, 1
.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.section .text, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHB1ENR
    ldr r1, =(1 | (1 << 22))
    str r1, [r0]
    ldr r0, =RCC_APB1ENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_APB2ENR
    movs r1, #(1 << 8)
    str r1, [r0]
    ldr r0, =DMA2_S0CR
    ldr r1, =DMA_SxCR_CIRC_MINC_16
    str r1, [r0]
    movs r1, #6
    str r1, [r0, #4]
    ldr r1, =ADC_DR
    str r1, [r0, #8]
    ldr r1, =SAMPLES
    str r1, [r0, #12]
    ldr r0, =ADC1
    ldr r1, =(2 << 20)
    str r1, [r0, #ADC_SQR1]
    ldr r1, =((0 << 0) | (1 << 5) | (4 << 10))
    str r1, [r0, #ADC_SQR3]
    ldr r1, =ADC_CR1_SCAN
    str r1, [r0, #ADC_CR1]
    ldr r1, =ADC_CR2_DMA_DDS | ADC_CR2_EXTEN_RISING | ADC_CR2_EXTSEL_TIM2_TRGO | ADC_CR2_ADON
    str r1, [r0, #ADC_CR2]
    ldr r0, =TIM2
    movs r1, #199
    str r1, [r0, #TIM_ARR]
    ldr r1, =TIM_CR2_MMS_UPDATE
    str r1, [r0, #TIM_CR2]
    ldr r1, =TIM_CR1_ARPE_CEN
    str r1, [r0, #TIM_CR1]
    ldr r0, =DMA2_S0CR
    ldr r1, =DMA_SxCR_CIRC_MINC_16 | DMA_SxCR_EN
    str r1, [r0]
1:  b 1b
    b 1b
