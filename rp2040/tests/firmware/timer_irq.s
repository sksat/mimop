@ Timer IRQ firmware: set up NVIC + Timer alarm, handler increments counter in SRAM.
@
@ Memory layout:
@   0x20010000: IRQ counter (handler writes here)
@   0x20010004: main loop marker (written after setup)
@
@ Register map:
@   NVIC_ISER      = 0xE000E100
@   VTOR           = 0xE000ED08
@   TIMER_BASE     = 0x40054000
@   TIMER_ALARM0   = TIMER_BASE + 0x10
@   TIMER_INTE     = TIMER_BASE + 0x38
@   TIMER_INTR     = TIMER_BASE + 0x34

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000                @ Initial SP
    .word reset_handler + 1         @ Reset vector
    .word 0                         @ NMI
    .word 0                         @ HardFault
    .space 0x30                     @ Reserved (exceptions 4-15)
    .word timer_irq_handler + 1     @ IRQ0 (exception 16) = Timer alarm0

.section .text
.thumb_func
.global reset_handler
reset_handler:
    @ Set VTOR to our vector table at 0x20000000
    ldr  r0, =0x20000000
    ldr  r1, =0xE000ED08    @ VTOR
    str  r0, [r1, #0]

    @ Enable IRQ0 in NVIC
    movs r0, #1
    ldr  r1, =0xE000E100    @ ISER
    str  r0, [r1, #0]

    @ Enable Timer alarm0 interrupt (INTE bit 0)
    movs r0, #1
    ldr  r1, =0x40054038    @ TIMER_INTE
    str  r0, [r1, #0]

    @ Set ALARM0 to fire at time = 2us
    movs r0, #2
    ldr  r1, =0x40054010    @ TIMER_ALARM0
    str  r0, [r1, #0]

    @ Write main-loop marker
    ldr  r1, =0x20010004
    movs r0, #0xBB
    str  r0, [r1, #0]

    @ Spin forever
    b    .

@ Timer alarm0 IRQ handler
.thumb_func
timer_irq_handler:
    @ Increment counter at 0x20010000
    ldr  r0, =0x20010000
    ldr  r1, [r0, #0]
    adds r1, #1
    str  r1, [r0, #0]

    @ Clear INTR (write 1 to bit 0)
    ldr  r0, =0x40054034    @ TIMER_INTR
    movs r1, #1
    str  r1, [r0, #0]

    @ Return from exception
    bx   lr

.pool
