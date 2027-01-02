@ Sends "hello" on UART1 (GP4) at 115200 baud, and prints what arrives on GP5 on UART0.
@ soc/rp2350/tests/firmware/link_uart.s does the same on the RP2350.
.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr  r1, =0x40014000      @ IO_BANK0
    movs r0, #2               @ UART
    str  r0, [r1, #0x24]      @ GPIO4_CTRL
    str  r0, [r1, #0x2c]      @ GPIO5_CTRL
    ldr  r4, =0x40034000      @ UART0
    ldr  r5, =0x40038000      @ UART1
    mov  r1, r4
    bl   setup
    mov  r1, r5
    bl   setup

    ldr  r0, =5000            @ Until the other board listens.
1:  subs r0, #1
    bne  1b
    ldr  r2, =message
2:  ldrb r0, [r2]
    adds r2, #1
    cmp  r0, #0
    beq  forward
    str  r0, [r5]
    b    2b

forward:
    ldr  r0, [r5, #0x18]      @ FR
    movs r1, #1 << 4          @ RXFE
    tst  r0, r1
    bne  forward
    ldr  r0, [r5]
    str  r0, [r4]
    b    forward

.thumb_func
setup:
    movs r0, #26
    str  r0, [r1, #0x24]      @ IBRD
    movs r0, #3
    str  r0, [r1, #0x28]      @ FBRD
    movs r0, #0x70
    str  r0, [r1, #0x2c]      @ LCR_H: 8N1, FIFO
    ldr  r0, =0x301
    str  r0, [r1, #0x30]      @ CR
    bx   lr

.align 2
message:
    .asciz "hello\n"
