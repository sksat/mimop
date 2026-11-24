@ Startup for dma_uart_tx_loop.c — vector table only
.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000            @ Initial SP
    .word reset_handler + 1     @ Reset vector (defined in C)
