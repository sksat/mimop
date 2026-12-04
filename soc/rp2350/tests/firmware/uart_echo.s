@ UART0 115200 8N1 RX echo on RP2350 M33.
.syntax unified
.cpu cortex-m33
.thumb
.section .vectors, "ax"
.word 0x20080000
.word reset_handler + 1
.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr r4, =0x40070000
    movs r0, #26
    str r0, [r4, #0x24]
    movs r0, #3
    str r0, [r4, #0x28]
    movs r0, #0x70          @ FIFO, 8-bit word; commits baud
    str r0, [r4, #0x2c]
    ldr r0, =0x301         @ UARTEN | TXE | RXE
    str r0, [r4, #0x30]
loop:
    ldr r0, [r4, #0x18]   @ FR
    tst r0, #0x10         @ RXFE
    bne loop
    ldr r0, [r4]
    str r0, [r4]
    b loop
