@ UART0 FIFO IRQ fixture. The RAM log records IRQ entry time, source, and bytes drained.
.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
    .space 0x38
    .space 20 * 4
    .word uart0_irq_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr r0, =0x20000000
    ldr r1, =0xe000ed08
    str r0, [r1]

    ldr r1, =0x20001000
    movs r0, #0
    str r0, [r1]
    str r0, [r1, #4]

    @ UART0, IO_BANK0, and PADS_BANK0 must leave reset before use.
    ldr r1, =0x4000f000
    ldr r0, =0x00400120
    str r0, [r1]

    ldr r1, =0x40034024
    movs r0, #26
    str r0, [r1]
    ldr r1, =0x40034028
    movs r0, #3
    str r0, [r1]
    ldr r1, =0x4003402c
    movs r0, #0x70
    str r0, [r1]
    ldr r1, =0x40034034
    movs r0, #0x10
    str r0, [r1]
    ldr r1, =0x40034038
    movs r0, #0x50
    str r0, [r1]
    ldr r1, =0x40034030
    ldr r0, =0x301
    str r0, [r1]
    ldr r1, =0xe000e100
    ldr r0, =0x00100000
    str r0, [r1]
main_loop:
    wfi
    b main_loop

.thumb_func
uart0_irq_handler:
    push {r4, r5, lr}
    ldr r0, =0x20001000
    ldr r1, [r0]
    cmp r1, #4
    bhs done
    lsls r2, r1, #4
    adds r2, #8
    adds r2, r0, r2
    ldr r3, =0x4005400c
    ldr r3, [r3]
    str r3, [r2]
    ldr r4, =0x40034040
    ldr r3, [r4]
    str r3, [r2, #4]
    movs r5, #0
    ldr r4, =0x40034018
    ldr r3, =0x40034000
rx_loop:
    ldr r0, [r4]
    movs r1, #0x10
    tst r0, r1
    bne rx_done
    ldr r0, [r3]
    adds r5, #1
    b rx_loop
rx_done:
    ldr r0, =0x20001000
    str r5, [r2, #8]
    ldr r1, [r0]
    adds r1, #1
    str r1, [r0]
    ldr r3, [r0, #4]
    adds r3, r5
    str r3, [r0, #4]
    ldr r0, =0x40034044
    movs r1, #0x50
    str r1, [r0]
done:
    pop {r4, r5, pc}
.pool
