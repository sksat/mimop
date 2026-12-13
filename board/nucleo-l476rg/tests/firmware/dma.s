.include "common.inc"
.equ DMA1, 0x40020000
.equ RX, DMA1+0x6c
.equ TX, DMA1+0x80
.equ buffer, 0x20000000
vector 17, tx_done
start
    vcp 35, 0xc0
    write RCC+0x48, 1
    write DMA1+0xa8, 0x02200000
    write RX+4, 2
    write RX+8, USART2+36
    write RX+12, buffer
    write RX, 0x81
    write ISER, 0x20000
    write TX+4, 3
    write TX+8, USART2+40
    write TX+12, message
    write TX, 0x93
wait_rx:
    ldr r0, =RX+4
    ldr r1, [r0]
    cmp r1, #0
    bne wait_rx
    ldr r2, =buffer
    wait_isr 128
    ldrb r1, [r2]
    str r1, [r4, #40]
    wait_isr 128
    ldrb r1, [r2, #1]
    str r1, [r4, #40]
    idle
.thumb_func
tx_done:
    write DMA1+4, 0x0f000000
    send '!'
    bx lr
message:
    .ascii "DMA"
