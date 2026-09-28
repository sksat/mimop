@ Dual-core SRAM contention: both cores write to the same SRAM bank
@ every iteration, causing bank contention on every tick.
@ Used for perf regression testing — exercises has_prior_sram_owner = true,
@ CPU1 snapshot creation, and rollback on contention.
@
@ SRAM bank striping: word-aligned addresses map to banks as
@ addr[3:2] mod 4 → bank 0-3. Both cores write to 0x20010000
@ (bank 0), guaranteeing contention every tick.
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

@ ─── Contention target (same bank for both cores) ───
.equ SRAM_TARGET,  0x20010000

@ ════════════════════════════════════════════
@ Vector table
@ ════════════════════════════════════════════
.section .vectors, "ax"
.align 2
    .word 0x20042000            @ Core 0 initial SP
    .word core0_main + 1        @ Reset vector (Thumb)

@ ════════════════════════════════════════════
@ Core 0: launch Core 1, then write to SRAM in tight loop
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

    @ Tight loop: write to SRAM bank 0 every iteration
    ldr  r2, =SRAM_TARGET
    movs r3, #0
core0_loop:
    str  r3, [r2, #0]
    adds r3, #1
    b    core0_loop

@ ════════════════════════════════════════════
@ Core 1: write to same SRAM bank in tight loop
@ ════════════════════════════════════════════
.thumb_func
.global core1_main
core1_main:
    ldr  r2, =SRAM_TARGET
    movs r3, #0
core1_loop:
    str  r3, [r2, #0]
    adds r3, #1
    b    core1_loop

.pool
