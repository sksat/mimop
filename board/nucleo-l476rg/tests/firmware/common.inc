.syntax unified
.cpu cortex-m4
.thumb
.equ RCC, 0x40021000
.equ GPIOA, 0x48000000
.equ GPIOC, 0x48000800
.equ USART2, 0x40004400
.equ LPUART1, 0x40008000
.equ EXTI, 0x40010400
.equ ISER, 0xe000e100
.equ SYST, 0xe000e010
.equ PWR, 0x40007000
.equ SCR, 0xe000ed10

.section .vectors,"a",%progbits
.word 0x20018000, reset
.macro vector n, handler
    .org (16+\n)*4
    .word \handler
.endm
.macro start
    .section .text.reset,"ax",%progbits
    .global reset
    .thumb_func
reset:
.endm
.macro write addr, value
    ldr r0, =\addr
    ldr r1, =\value
    str r1, [r0]
.endm
.macro vcp brr=35, dma=0
    write RCC+0x4c, 5
    write RCC+0x58, 0x10020000
    write GPIOA, 0xabffffaf
    write GPIOA+0x20, 0x7700
    ldr r4, =USART2
    write USART2+12, \brr
    write USART2+8, \dma
    write USART2, 13
.endm
.macro wait_isr mask
1:  ldr r1, [r4, #28]
    tst r1, #\mask
    beq 1b
.endm
.macro send byte
    wait_isr 128
    movs r1, #\byte
    str r1, [r4, #40]
.endm
.macro button
    write RCC+0x60, 1
    write GPIOC, 0xf3ffffff
    write 0x40010014, 0x20
    write EXTI+12, 0x2000
    write EXTI, 0x2000
    write ISER+4, 0x100
.endm
.macro idle
9:  wfi
    b 9b
.endm
