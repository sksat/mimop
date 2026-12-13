.syntax unified
.cpu cortex-m0plus
.thumb
/* RM0444 GPIO, RCC, USART2 and ARMv6-M SysTick; UM2324 VCP is PA2/PA3 AF1. */
.equ RCC_IOPENR, 0x40021034
.equ RCC_APBENR1, 0x4002103c
.equ GPIOA_MODER, 0x50000000
.equ GPIOA_AFRL, 0x50000020
.equ GPIOA_BSRR, 0x50000018
.equ USART2_ISR, 0x4000441c
.equ USART2_TDR, 0x40004428
.equ USART2_BRR, 0x4000440c
.equ USART2_CR1, 0x40004400
.equ SYST_CSR, 0xe000e010
.equ SYST_RVR, 0xe000e014
.equ SYST_CVR, 0xe000e018
.ifndef RELOAD
.equ RELOAD, 16000
.endif
.if RELOAD < 1 || RELOAD > 0x1000000
.error "RELOAD - 1 must fit the 24-bit SysTick RVR"
.endif
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.rept 13
.word 0
.endr
.word systick + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_IOPENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_APBENR1
    ldr r1, =0x20000
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =0xfffff30f
    ands r1, r2
    ldr r2, =0x4a0
    orrs r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    ldr r2, =0xffff00ff
    ands r1, r2
    ldr r2, =0x1100
    orrs r1, r2
    str r1, [r0]
    ldr r0, =USART2_BRR
    movs r1, #139
    str r1, [r0]
    ldr r0, =USART2_CR1
    movs r1, #9
    str r1, [r0]
    ldr r4, =USART2_ISR
    ldr r5, =message
send:
    ldrb r6, [r5]
    adds r5, r5, #1
    cmp r6, #0
    beq sent
poll_txe:
    ldr r1, [r4]
    movs r2, #128
    tst r1, r2
    beq poll_txe
    str r6, [r4, #12]
    b send
sent:
    ldr r0, =SYST_RVR
    ldr r1, =RELOAD - 1
    str r1, [r0]
    movs r1, #0
    str r1, [r0, #4]
    movs r1, #7
    ldr r0, =SYST_CSR
    str r1, [r0]
sleep:
    wfi
    b sleep
.thumb_func
systick:
    ldr r0, =GPIOA_BSRR
    ldr r1, =0x20000000
    ldr r2, [r1]
    cmp r2, #0
    bne turn_off
    movs r2, #1
    str r2, [r1]
    movs r2, #32
    str r2, [r0]
    bx lr
turn_off:
    movs r2, #0
    str r2, [r1]
    ldr r2, =0x200000
    str r2, [r0]
    bx lr
.section .rodata
message: .asciz "Hello from G071\r\n"
