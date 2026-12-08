@ Dual-core test firmware:
@ Core 0 launches Core 1 via SIO FIFO boot protocol.
@ Core 1 writes marker 0xC1C1 to 0x20010004, then loops.
@ Core 0 writes marker 0xC0C0 to 0x20010000, then loops.
@
@ Boot protocol sequence (Core 0 → FIFO_WR):
@   0, 0, 1, VTOR, SP, ENTRY
@ The emulated boot ROM echoes each value (ENTRY included)
@ back via FIFO_RD and launches Core 1 on the 6th value.
@ The ENTRY echo is stored at 0x20010008 for the test.

.syntax unified
.cpu cortex-m0plus
.thumb

@ ─── SIO addresses ───
.equ SIO_BASE,     0xD0000000
.equ FIFO_ST,      SIO_BASE + 0x050
.equ FIFO_WR,      SIO_BASE + 0x054
.equ FIFO_RD,      SIO_BASE + 0x058

@ ─── Shared memory markers ───
.equ MARKER_CORE0, 0x20010000
.equ MARKER_CORE1, 0x20010004
.equ ENTRY_ECHO,   0x20010008

@ ─── Core 1 parameters ───
.equ CORE1_VTOR,   0x20000000   @ same VTOR (vector table in SRAM)
.equ CORE1_SP,     0x20041000   @ Core 1 stack

@ ════════════════════════════════════════════
@ Vector table (Core 0 uses this at boot)
@ ════════════════════════════════════════════
.section .vectors, "ax"
.align 2
    .word 0x20042000            @ Core 0 initial SP
    .word core0_main + 1        @ Reset vector (Thumb)

@ ════════════════════════════════════════════
@ Core 0 code: launch Core 1, then write marker
@ ════════════════════════════════════════════
.section .text
.thumb_func
.global core0_main
.type core0_main, %function
core0_main:
    @ Prepare FIFO_WR address in R6
    ldr  r6, =FIFO_WR

    @ Consume the ROM power-on ready zero, then send the boot sequence.
    @ On hardware the ROM pushes this before it waits for our first word.
    ldr  r1, [r6, #4]

    @ Send boot protocol sequence: 0, 0, 1, VTOR, SP, ENTRY
    @ Value 1: 0
    movs r0, #0
    str  r0, [r6, #0]
    @ Read echo (FIFO_RD = FIFO_WR + 4)
    ldr  r1, [r6, #4]

    @ Value 2: 0
    movs r0, #0
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    @ Value 3: 1
    movs r0, #1
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    @ Value 4: VTOR
    ldr  r0, =CORE1_VTOR
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    @ Value 5: SP
    ldr  r0, =CORE1_SP
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    @ Value 6: ENTRY (Core 1 entry point, Thumb bit set by .thumb_func)
    ldr  r0, =core1_main
    str  r0, [r6, #0]
    @ The boot ROM echoes ENTRY too before Core 1 jumps to it; keep the
    @ echo for the test to check.
    ldr  r1, [r6, #4]
    ldr  r2, =ENTRY_ECHO
    str  r1, [r2, #0]

    @ Write Core 0 marker
    ldr  r2, =MARKER_CORE0
    ldr  r3, =0xC0C0
    str  r3, [r2, #0]

    @ Done — spin
    b    .
.size core0_main, . - core0_main

@ ════════════════════════════════════════════
@ Core 1 code: write marker, then loop
@ ════════════════════════════════════════════
.thumb_func
.global core1_main
.type core1_main, %function
core1_main:
    ldr  r2, =MARKER_CORE1
    ldr  r3, =0xC1C1
    str  r3, [r2, #0]

    @ Done — spin
    b    .
.size core1_main, . - core1_main

.pool
