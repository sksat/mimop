@ The 16384 direct-mapped halfword slots span 32 KiB. Alternating
@ blocks one span apart forces misses even for identical NOPs.

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr  r7, =block_a + 1
    ldr  r6, =block_b + 1
    bx   r7

.pool
.align 2
.thumb_func
block_a:
    .rept 1000
    nop
    .endr
    bx   r6

.space 0x8000 - 2 * 1001

.thumb_func
block_b:
    .if (block_b - block_a) != 0x8000
    .error "Blocks must be one decode cache span apart"
    .endif
    .rept 1000
    nop
    .endr
    bx   r7
