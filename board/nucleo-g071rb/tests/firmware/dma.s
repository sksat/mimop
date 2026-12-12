.syntax unified
.cpu cortex-m0plus
.thumb
/* DMAMUX routes USART2 TX and RX independently to DMA1 channels 1 and 2. */
.equ RCC_IOPENR, 0x40021034
.equ RCC_AHBENR, 0x40021038
.equ RCC_APBENR1, 0x4002103c
.equ GPIOA_MODER, 0x50000000
.equ GPIOA_AFRL, 0x50000020
.equ USART2, 0x40004400
.equ DMA1, 0x40020000
.equ DMAMUX, 0x40020800
.equ NVIC_ISER, 0xe000e100
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.org 100
.word dma_irq + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_IOPENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_AHBENR
    str r1, [r0]
    ldr r0, =RCC_APBENR1
    ldr r1, =0x20000
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =0xffffff0f
    ands r1, r2
    movs r2, #0xa0
    orrs r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    ldr r2, =0xffff00ff
    ands r1, r2
    ldr r2, =0x1100
    orrs r1, r2
    str r1, [r0]
    ldr r4, =USART2
    movs r1, #139
    str r1, [r4, #12]
    movs r1, #0xc0
    str r1, [r4, #8]
    movs r1, #13
    str r1, [r4]
    ldr r0, =0x20000000
    movs r1, #68
    strb r1, [r0]
    movs r1, #77
    strb r1, [r0, #1]
    ldr r0, =DMAMUX
    movs r1, #53
    str r1, [r0]
    movs r1, #52
    str r1, [r0, #4]
    ldr r0, =DMA1
    movs r1, #2
    str r1, [r0, #12]
    ldr r1, =0x40004428
    str r1, [r0, #16]
    ldr r1, =0x20000000
    str r1, [r0, #20]
    movs r1, #2
    str r1, [r0, #0x20]
    ldr r1, =0x40004424
    str r1, [r0, #0x24]
    ldr r1, =0x20000008
    str r1, [r0, #0x28]
    ldr r1, =0x81
    str r1, [r0, #0x1c]
    ldr r1, =0x93
    str r1, [r0, #8]
    ldr r0, =NVIC_ISER
    ldr r1, =0x200
    str r1, [r0]
wait_rx_dma:
    ldr r0, =DMA1
    ldr r1, [r0, #0x20]
    cmp r1, #0
    bne wait_rx_dma
    ldr r6, =0x20000008
    movs r7, #2
echo:
    ldrb r5, [r6]
    adds r6, #1
    bl send
    subs r7, #1
    bne echo
done:
    wfi
    b done
.thumb_func
send:
    movs r2, #128
wait_txe:
    ldr r1, [r4, #0x1c]
    tst r1, r2
    beq wait_txe
    str r5, [r4, #0x28]
    bx lr
.thumb_func
dma_irq:
    ldr r0, =DMA1
    movs r1, #15
    str r1, [r0, #4]
    ldr r0, =0x20000010
    movs r1, #1
    str r1, [r0]
    bx lr
