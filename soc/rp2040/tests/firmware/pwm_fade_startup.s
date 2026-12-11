.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
    .space 18 * 4
    .word pwm_irq_handler + 1
