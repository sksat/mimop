.syntax unified
.cpu cortex-m4
.thumb
.equ RCC_AHB1ENR, 0x40021048
.equ RCC_AHB2ENR, 0x4002104c
.equ RCC_APB1ENR1, 0x40021058
.equ RCC_CCIPR, 0x40021088
.equ GPIOA_MODER, 0x48000000
.equ ADC1, 0x50040000
.equ ADC_COMMON, 0x50040300
.equ DMA1, 0x40020000
.equ TIM3, 0x40000400
.equ DMA1_CSELR, DMA1+0xa8
.equ ADC_CR, ADC1+0x08
.equ ADC_CFGR, ADC1+0x0c
.equ ADC_SMPR1, ADC1+0x14
.equ ADC_SQR1, ADC1+0x30
.equ ADC_DR, ADC1+0x40
.equ ADC_ADVREGEN, 1 << 28
.equ ADC_ADCAL, 1 << 31
.equ ADC_ADEN, 1
.equ ADC_ADSTART, 1 << 2
.equ ADC_ISR_ADRDY, 1
.equ ADC_EXTEN_RISING, 1 << 10
.equ ADC_EXTSEL_TIM3_TRGO, 4 << 6
.equ ADC_DMAEN, 1
.equ ADC_DMACFG, 1 << 1
.equ TIM_CR2_MMS_UPDATE, 2 << 4
.equ DMA_CCR_EN, 1
.equ DMA_CCR_CIRC, 1 << 5
.equ DMA_CCR_MINC, 1 << 7
.equ DMA_CCR_PSIZE16, 1 << 8
.equ DMA_CCR_MSIZE16, 1 << 10
.equ BUFFER, 0x20000040
.include "common.inc"
start
    write RCC_AHB1ENR, 1
    write RCC_AHB2ENR, (1 | (1 << 13))
    write RCC_APB1ENR1, 2
    write RCC_CCIPR, (3 << 28)
    write ADC_COMMON+0x08, (1 << 16)
    write GPIOA_MODER, 0xffffefff
    write ADC_CR, ADC_ADVREGEN
    ldr r0, =4000
1:  subs r0, #1
    bne 1b
    write ADC_CR, (ADC_ADVREGEN | ADC_ADCAL)
2:  ldr r0, =ADC_CR
    ldr r1, [r0]
    ldr r2, =ADC_ADCAL
    tst r1, r2
    bne 2b
    write ADC_SMPR1, 0
    write ADC_SQR1, (2 | (1 << 6) | (2 << 12) | (3 << 18))
    write ADC_CFGR, (ADC_EXTEN_RISING | ADC_EXTSEL_TIM3_TRGO | ADC_DMAEN | ADC_DMACFG)
    write DMA1_CSELR, 0
    write DMA1+0x0c, 3
    write DMA1+0x10, ADC_DR
    write DMA1+0x14, BUFFER
    write DMA1+0x08, (DMA_CCR_EN | DMA_CCR_CIRC | DMA_CCR_MINC | DMA_CCR_PSIZE16 | DMA_CCR_MSIZE16)
    write ADC_CR, (ADC_ADVREGEN | ADC_ADEN)
3:  ldr r0, =ADC1
    ldr r1, [r0]
    tst r1, #1
    beq 3b
    write ADC_CR, (ADC_ADVREGEN | ADC_ADEN | ADC_ADSTART)
    write TIM3+0x04, TIM_CR2_MMS_UPDATE
    write TIM3+0x2c, 19
    write TIM3, 1
    idle
