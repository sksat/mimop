.syntax unified
.cpu cortex-m4
.thumb

/* RM0383 §6.3, §8.4, §19.6; PM0214 §4.5. */
.equ RCC_AHB1ENR, 0x40023830
.equ RCC_APB1ENR, 0x40023840
.equ GPIOA_MODER, 0x40020000
.equ GPIOA_AFRL,  0x40020020
.equ GPIOA_BSRR,  0x40020018
.equ GPIOC_IDR,   0x40020810
.equ USART2_SR,   0x40004400
.equ USART2_DR,   0x40004404
.equ USART2_BRR,  0x40004408
.equ USART2_CR1,  0x4000440c
.equ SYST_CSR,    0xe000e010
.equ SYST_RVR,    0xe000e014
.equ SYST_CVR,    0xe000e018
.equ GPIOAEN,     (1 << 0)
.equ GPIOCEN,     (1 << 2)
.equ USART2EN,    (1 << 17)
.equ PA5_MODE,    (1 << 10)
.equ PA5_MASK,    (3 << 10)
.equ PA2_PA3_MASK,(15 << 4)
.equ PA2_PA3_AF,  (10 << 4)
.equ PA2_PA3_AFR_MASK, (255 << 8)
.equ PA2_PA3_AF7, (0x77 << 8)
.equ PC13,        (1 << 13)
.equ PA5_SET,     (1 << 5)
.equ PA5_RESET,   (1 << 21)
.equ USART_TXE,   (1 << 7)
.equ USART_TC,    (1 << 6)
.equ USART_UE,    (1 << 13)
.equ USART_TE,    (1 << 3)
.equ USART_RE,    (1 << 2)
.equ SYST_ENABLE, (1 << 0)
.equ SYST_CLKSOURCE, (1 << 2)
.equ SYST_COUNTFLAG, (1 << 16)
@ Tests rely on this default; the web sample overrides it for a visible blink.
.ifndef RELOAD
.equ RELOAD,      4096
.endif
.equ K_SLOW,      4
.equ K_FAST,      1
/* HSI 16 MHz, OVER8=0, 115200: USARTDIV=16e6/(16*115200)=8.68;
   mantissa=8, fraction=round(.68*16)=11, BRR=0x8b=139
   (115107 baud, 0.08% error). RM0383 §19.3.4. */
.equ BRR_115200,  0x8b

.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHB1ENR
    ldr r1, [r0]
    orr r1, r1, #(GPIOAEN | GPIOCEN)
    str r1, [r0]
    ldr r0, =RCC_APB1ENR
    ldr r1, [r0]
    orr r1, r1, #USART2EN
    str r1, [r0]

    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    bic r1, r1, #(PA5_MASK | PA2_PA3_MASK)
    orr r1, r1, #(PA5_MODE | PA2_PA3_AF)
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    bic r1, r1, #PA2_PA3_AFR_MASK
    orr r1, r1, #PA2_PA3_AF7
    str r1, [r0]
    /* PC13 remains input; the board provides B1's pull-up (UM1724 §6.5). */

    ldr r4, =USART2_SR
    movs r1, #BRR_115200
    str r1, [r4, #(USART2_BRR - USART2_SR)]
    ldr r1, =(USART_UE | USART_TE | USART_RE)
    str r1, [r4, #(USART2_CR1 - USART2_SR)]
    ldr r5, =message
send:
    ldrb r6, [r5], #1
    cbz r6, sent
poll_txe:
    ldr r1, [r4]
    tst r1, #USART_TXE
    beq poll_txe
    str r6, [r4, #(USART2_DR - USART2_SR)]
    b send
sent:
poll_tc:
    ldr r1, [r4]
    tst r1, #USART_TC
    beq poll_tc

    ldr r4, =SYST_CSR
    ldr r1, =(RELOAD - 1)
    str r1, [r4, #(SYST_RVR - SYST_CSR)]
    movs r1, #0
    str r1, [r4, #(SYST_CVR - SYST_CSR)]
    movs r1, #(SYST_CLKSOURCE | SYST_ENABLE)
    str r1, [r4]
    ldr r5, =GPIOC_IDR
    ldr r7, =GPIOA_BSRR
    ldr r10, =PA5_RESET
    movs r8, #0
    movs r9, #PA5_SET
half_period:
    ldr r1, [r5]
    tst r1, #PC13
    ite eq
    moveq r6, #K_FAST
    movne r6, #K_SLOW
wait_wrap:
    ldr r1, [r4]
    tst r1, #SYST_COUNTFLAG
    beq wait_wrap
    subs r6, r6, #1
    bne wait_wrap
    str r9, [r7]
    cmp r9, #PA5_SET
    ite eq
    moveq r9, r10
    movne r9, #PA5_SET
    adds r8, r8, #1
    b half_period
.section .rodata
message: .asciz "Hello, Nucleo!\r\n"
