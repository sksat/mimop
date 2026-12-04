@ UART0 paced RX fixture. The main loop touches only registers and SRAM.
@ Log: 0x20001000 = count; 0x20001004 = (byte, TIMER_TIMELR) pairs.
@ Kept clear of the image: 0x20000100 lies inside this file's literal pool.
.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1
    .word 0
    .word 0
    .space 0x30                 @ Exceptions 4..15
    .space 20 * 4              @ IRQ 0..19
    .word uart0_irq_handler + 1 @ UART0_IRQ = IRQ 20

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr  r0, =0x20000000
    ldr  r1, =0xe000ed08       @ VTOR
    str  r0, [r1]

    ldr  r1, =0x20001000
    movs r0, #0
    str  r0, [r1]             @ Empty ISR log

    ldr  r1, =0x40034024      @ UART0 IBRD
    movs r0, #26
    str  r0, [r1]
    ldr  r1, =0x40034028      @ UART0 FBRD
    movs r0, #3
    str  r0, [r1]
    ldr  r1, =0x4003402c      @ UART0 LCR_H: 8N1, FEN=0
    movs r0, #0x60            @ Also commits the baud divisors
    str  r0, [r1]
    ldr  r1, =0x40034038      @ UART0 IMSC: RXIM
    movs r0, #0x10
    str  r0, [r1]
    ldr  r1, =0x40034030      @ UART0 CR: UARTEN | TXE | RXE
    ldr  r0, =0x301
    str  r0, [r1]

    ldr  r1, =0xe000e100      @ NVIC ISER: IRQ 20
    ldr  r0, =0x00100000
    str  r0, [r1]

    ldr  r2, =0x20001040      @ SRAM main-loop counter
    movs r3, #0
main_loop:
    adds r3, #1
    str  r3, [r2]
    b    main_loop

.thumb_func
uart0_irq_handler:
    push {r4, r5, lr}
    ldr  r0, =0x40034000      @ UART0 DR, consumes one byte
    ldr  r1, [r0]
    movs r2, #0xff
    ands r1, r2
    ldr  r2, =0x4005400c      @ TIMER TIMELR
    ldr  r2, [r2]
    ldr  r3, =0x20001000
    ldr  r4, [r3]             @ Count; cap log at four entries
    cmp  r4, #4
    bhs  echo
    lsls r5, r4, #3
    adds r5, #4
    adds r5, r3, r5
    str  r1, [r5]
    str  r2, [r5, #4]
    adds r4, #1
    str  r4, [r3]
echo:
    str  r1, [r0]             @ UART0 DR echo
    pop  {r4, r5, pc}

.pool
