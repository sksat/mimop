.equ DMA_IRQ, 1
.include "common.inc"
    vcp 556
    ldr r0, =RCC
    movs r1, #3
    str r1, [r0, #0xd8]
    ldr r0, =0xe000e104
    mov r1, #(1<<24)
    str r1, [r0]
    ldr r4, =0x40020400
    ldr r5, =0x30000000
    ldr r0, =0x24000000
    ldr r1, =0x12345678
    str r1, [r0]
    str r0, [r4, #24]
    str r5, [r4, #28]
    movs r0, #1
    str r0, [r4, #20]
    movw r0, #0x5091
    str r0, [r4, #16]
1:  ldr r0, [r5, #4]
    cmp r0, #0
    beq 1b
    ldr r0, =USART3
    movs r1, #128
    str r1, [r0, #8]
    ldr r0, =0x40020804
    movs r1, #46
    str r1, [r0]
    ldr r0, =0x40020028
    ldr r1, =USART3+40
    str r1, [r0, #8]
    adr r1, message
    str r1, [r0, #12]
    movs r1, #5
    str r1, [r0, #4]
    movw r1, #0x441
    str r1, [r0]
    ldr r0, =0x20000000
    str r0, [r4, #28]
    movs r0, #1
    str r0, [r4, #20]
    movw r0, #0x5085
    str r0, [r4, #16]
    idle
.thumb_func
dma_irq:
    ldr r0, [r4]
    str r0, [r4, #8]
    tst r0, #8
    ite ne
    strne r0, [r5, #8]
    streq r0, [r5, #4]
    bx lr
.align 2
message: .ascii "DMA3\n"
