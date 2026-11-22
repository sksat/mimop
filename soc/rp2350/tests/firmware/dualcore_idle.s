@ Dual-core idle (RP2350 / Cortex-M33): core0 launches core1 through the
@ SIO FIFO boot handshake (0, 0, 1, VTOR, SP, ENTRY), then both cores spin
@ in `b .` without touching MMIO or SRAM. Used by tests/perf_regression.rs
@ and tests/batch_equivalence.rs to measure / check the lockstep dual-core
@ CPU-only batch path of `Rp2350System::run_until`. Mirrors
@ soc/rp2040/tests/firmware/dualcore_idle.s.

.syntax unified
.cpu cortex-m33
.thumb

.equ SIO_BASE,     0xD0000000
.equ FIFO_WR,      SIO_BASE + 0x054

.equ CORE1_VTOR,   0x20000000
.equ CORE1_SP,     0x20041000

.section .vectors, "ax"
.align 2
    .word 0x20042000            @ core 0 initial SP
    .word core0_main + 1        @ reset vector (Thumb)

.section .text
.thumb_func
.global core0_main
core0_main:
    ldr  r6, =FIFO_WR

    @ Boot protocol: 0, 0, 1, VTOR, SP, ENTRY; read back each ROM echo.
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
    ldr  r1, [r6, #4]           @ ROM echoes ENTRY too

.global core0_spin
core0_spin:
    b    .

.thumb_func
.global core1_main
core1_main:
    b    .

.pool
