@ System Stop (PWR_CPUCR.PDDS_Dn = 0, SLEEPDEEP) woken by B1 (PC13) on EXTI13.
@ Each wake counts in AXI SRAM, toggles LD1 (PB0), clears the pending bit and
@ returns to Stop, so a periodic B1 edge exercises entry, freeze and wake.
.equ B1_IRQ, 1
.include "common.inc"
.equ RCC_AHB4ENR, RCC + 0xe0
.equ RCC_APB4ENR, RCC + 0xf4
.equ GPIOB_MODER, GPIOB + 0x00
.equ GPIOB_ODR, GPIOB + 0x14
.equ GPIOC_MODER, GPIOC + 0x00
.equ SYSCFG_EXTICR4, 0x58000400 + 0x14
.equ EXTI_RTSR1, 0x58000000 + 0x00
.equ EXTI_CPUIMR1, 0x58000000 + 0x80
.equ EXTI_CPUPR1, 0x58000000 + 0x88
.equ PWR_CPUCR, PWR + 0x10
.equ SCB_SCR, 0xe000ed10
.equ SCR_SLEEPDEEP, 1 << 2
.equ NVIC_ISER1, 0xe000e104
.equ EXTI15_10_ISER1_BIT, 1 << (40 - 32)
.equ EXTI13, 1 << 13
.equ EXTICR4_EXTI13_PC, 2 << 4
.equ LD1, 1
.equ COUNT, 0x24000040

.macro write addr, value
    ldr r0, =\addr
    ldr r1, =\value
    str r1, [r0]
.endm

    write RCC_AHB4ENR, 6
    write RCC_APB4ENR, 2
    ldr r0, =GPIOB_MODER
    ldr r1, [r0]
    bic r1, #3
    orr r1, #1
    str r1, [r0]
    ldr r0, =GPIOC_MODER
    ldr r1, [r0]
    bic r1, #(3 << 26)
    str r1, [r0]
    write SYSCFG_EXTICR4, EXTICR4_EXTI13_PC
    write EXTI_RTSR1, EXTI13
    write EXTI_CPUIMR1, EXTI13
    write NVIC_ISER1, EXTI15_10_ISER1_BIT
    write PWR_CPUCR, 0
    write SCB_SCR, SCR_SLEEPDEEP
    idle

.thumb_func
exti_irq:
    ldr r0, =COUNT
    ldr r1, [r0]
    adds r1, #1
    str r1, [r0]
    ldr r0, =GPIOB_ODR
    ldr r1, [r0]
    eor r1, #LD1
    str r1, [r0]
    write EXTI_CPUPR1, EXTI13
    dsb
    bx lr
