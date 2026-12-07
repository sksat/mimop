.syntax unified
.cpu cortex-m4
.thumb

.equ RCC_AHB1ENR, 0x40023830
.equ RCC_APB1ENR, 0x40023840
.equ GPIOA_MODER, 0x40020000
.equ GPIOA_AFRL, 0x40020020
.equ USART2_BRR, 0x40004408
.equ USART2_CR1, 0x4000440c
.equ USART2_CR3, 0x40004414
.equ USART2_DR, 0x40004404
.equ DMA1_HISR, 0x40026004
.equ DMA1_HIFCR, 0x4002600c
.equ DMA1_S6CR, 0x400260a0
.equ DMA2_LISR, 0x40026400
.equ DMA2_LIFCR, 0x40026408
.equ DMA2_S0CR, 0x40026410
.equ NVIC_ISER0, 0xe000e100
.equ NVIC_ISER1, 0xe000e104
.equ SYST_CSR, 0xe000e010
.equ SYST_RVR, 0xe000e014
.equ SYST_CVR, 0xe000e018
.equ m2m_count, 0x20000000
.equ tx_half_count, 0x20000004
.equ tx_done_count, 0x20000008
.equ m2m_tick, 0x2000000c
.equ tx_half_tick, 0x20000010
.equ tx_done_tick, 0x20000014
.equ copy_dst, 0x20000040

.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.org (16 + 17) * 4
.word dma1_s6_isr + 1
.org (16 + 56) * 4
.word dma2_s0_isr + 1

.section .text, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHB1ENR
    ldr r1, =((1 << 22) | (1 << 21) | 1)
    str r1, [r0]
    ldr r0, =RCC_APB1ENR
    ldr r1, =(1 << 17)
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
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
    ldr r0, =USART2_CR3
    movs r1, #(1 << 7)
    str r1, [r0]

    ldr r0, =SYST_RVR
    ldr r1, =0xffffff
    str r1, [r0]
    ldr r0, =SYST_CVR
    movs r1, #0
    str r1, [r0]
    ldr r0, =SYST_CSR
    movs r1, #5
    str r1, [r0]

    ldr r0, =NVIC_ISER0
    ldr r1, =(1 << 17)
    str r1, [r0]
    ldr r0, =NVIC_ISER1
    ldr r1, =(1 << 24)
    str r1, [r0]

    ldr r0, =DMA2_S0CR
    movs r1, #4
    str r1, [r0, #4]
    ldr r1, =copy_src
    str r1, [r0, #8]
    ldr r1, =copy_dst
    str r1, [r0, #12]
    movs r1, #4
    str r1, [r0, #20]
    ldr r1, =((2 << 6) | (2 << 11) | (2 << 13) | (1 << 9) | (1 << 10) | (1 << 4) | 1)
    str r1, [r0]
1:
    ldr r0, =m2m_count
    ldr r1, [r0]
    cmp r1, #1
    bne 1b

    ldr r0, =DMA1_S6CR
    movs r1, #6
    str r1, [r0, #4]
    ldr r1, =USART2_DR
    str r1, [r0, #8]
    ldr r1, =message
    str r1, [r0, #12]
    ldr r1, =((4 << 25) | (1 << 6) | (1 << 10) | (1 << 3) | (1 << 4) | 1)
    str r1, [r0]
2:
    ldr r0, =tx_done_count
    ldr r1, [r0]
    cmp r1, #1
    bne 2b
3:
    wfi
    b 3b

.thumb_func
dma2_s0_isr:
    ldr r0, =SYST_CVR
    ldr r1, [r0]
    ldr r0, =m2m_tick
    str r1, [r0]
    ldr r0, =DMA2_LISR
    ldr r1, [r0]
    tst r1, #(1 << 5)
    beq 1f
    ldr r0, =DMA2_LIFCR
    movs r1, #(1 << 5)
    str r1, [r0]
    ldr r0, =m2m_count
    ldr r1, [r0]
    adds r1, #1
    str r1, [r0]
1:
    bx lr

.thumb_func
dma1_s6_isr:
    ldr r0, =SYST_CVR
    ldr r1, [r0]
    ldr r0, =DMA1_HISR
    ldr r2, [r0]
    tst r2, #(1 << 20)
    beq 1f
    ldr r0, =tx_half_tick
    str r1, [r0]
    ldr r0, =tx_half_count
    ldr r3, [r0]
    adds r3, #1
    str r3, [r0]
1:
    tst r2, #(1 << 21)
    beq 2f
    ldr r0, =tx_done_tick
    str r1, [r0]
    ldr r0, =tx_done_count
    ldr r3, [r0]
    adds r3, #1
    str r3, [r0]
2:
    ldr r0, =DMA1_HIFCR
    ldr r1, =((1 << 20) | (1 << 21) | (1 << 19))
    str r1, [r0]
    bx lr

.section .rodata
.align 2
copy_src: .word 0x11223344, 0x55667788, 0xaabbccdd, 0xdeadbeef
message: .ascii "DMA OK"
