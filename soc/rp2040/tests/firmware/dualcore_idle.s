@ Dual-core idle: both cores run tight infinite loops (B .).
@ Used for perf regression testing — measures dual-core overhead
@ when neither core writes to SRAM (has_prior_sram_owner = false,
@ CPU1 snapshot is skipped).
@
@ Boot protocol sequence (Core 0 → FIFO_WR):
@   0, 0, 1, VTOR, SP, ENTRY

.syntax unified
.cpu cortex-m0plus
.thumb

@ ─── SIO addresses ───
.equ SIO_BASE,     0xD0000000
.equ FIFO_WR,      SIO_BASE + 0x054

@ ─── Core 1 parameters ───
.equ CORE1_VTOR,   0x20000000
.equ CORE1_SP,     0x20041000

@ ════════════════════════════════════════════
@ Vector table
@ ════════════════════════════════════════════
.section .vectors, "ax"
.align 2
    .word 0x20042000            @ Core 0 initial SP
    .word core0_main + 1        @ Reset vector (Thumb)

@ ════════════════════════════════════════════
@ Core 0: launch Core 1, then spin
@ ════════════════════════════════════════════
.section .text
.thumb_func
.global core0_main
core0_main:
    ldr  r6, =FIFO_WR

    @ Boot protocol: 0, 0, 1, VTOR, SP, ENTRY
    movs r0, #0
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    movs r0, #0
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    movs r0, #1
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    ldr  r0, =CORE1_VTOR
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    ldr  r0, =CORE1_SP
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]

    ldr  r0, =core1_main
    str  r0, [r6, #0]
    ldr  r1, [r6, #4]            @ ROM echoes ENTRY too

    @ Spin — no SRAM writes
    b    .

@ ════════════════════════════════════════════
@ Core 1: spin immediately
@ ════════════════════════════════════════════
.thumb_func
.global core1_main
core1_main:
    b    .

.pool
