@ Decode cache thrash: alternates between two code blocks separated by
@ exactly 8KB (CACHE_SIZE * 2 bytes), causing every instruction fetch to
@ evict the corresponding entry from the prior block.
@
@ The decode cache has 4096 entries, direct-mapped by (pc >> 1) & 0xFFF.
@ Two blocks at offset 0 and 0x2000 (8KB) map to identical cache indices,
@ so alternating between them produces near-100% miss rate at steady state.
@
@ Layout:
@   0x20000008: reset_handler → setup R7/R6, jump to block_a
@   0x20000020: block_a (1000 NOPs + BX R6)  [~2KB]
@   0x20002020: block_b (1000 NOPs + BX R7)  [~2KB, at block_a + 8KB]
@
@ Used for perf regression testing — detects decode cache regressions.

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000            @ SP
    .word reset_handler + 1     @ Reset vector

.section .text
.thumb_func
.global reset_handler
reset_handler:
    @ R7 = address of block_a (Thumb bit set for BX)
    ldr  r7, =block_a + 1
    @ R6 = address of block_b (Thumb bit set for BX)
    ldr  r6, =block_b + 1
    @ Start with block_a
    bx   r7

.pool

@ ═══════════════════════════════════════════════════
@ Block A: 1000 NOPs, then jump to block_b
@ ═══════════════════════════════════════════════════
.align 2
.thumb_func
block_a:
    .rept 1000
    nop
    .endr
    bx   r6

@ Pad to ensure block_b starts exactly 8KB (0x2000) after block_a.
@ block_a is 1000*2 + 2 = 2002 bytes. We need 8192 - 2002 = 6190 bytes of padding.
.align 2
.space 6188

@ ═══════════════════════════════════════════════════
@ Block B: 1000 NOPs, then jump to block_a
@ Maps to same cache indices as block_a (8KB apart).
@ ═══════════════════════════════════════════════════
.thumb_func
block_b:
    .rept 1000
    nop
    .endr
    bx   r7
