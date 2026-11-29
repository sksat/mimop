@ Vector table shared by both cores (core 1 gets it as its VTOR through the
@ launch handshake). Only TIMER_IRQ_0 (IRQ 0) has a handler; core 1 is the
@ only core that enables it. Core0 uses scratch bank 5; core1 bank 4.
.syntax unified
.cpu cortex-m0plus
.thumb
.section .vectors, "ax"
.align 8
.global vectors
vectors:
    .word 0x20042000            @ Core 0 initial SP
    .word reset_handler + 1     @ Reset
    .rept 14
    .word fault_spin + 1        @ NMI .. SysTick
    .endr
    .word timer_irq0_handler + 1 @ IRQ 0: TIMER_IRQ_0
    .rept 31
    .word fault_spin + 1
    .endr

.text
.thumb_func
fault_spin:
    b fault_spin
