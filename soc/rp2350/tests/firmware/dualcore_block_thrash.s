@ Pin the fused dual-core cost of code that does not fit the block cache.
@ The cores share 1024 slots and each visits about 1024 blocks of its own
@ in turn. They write separate words, so no pair of chains conflicts.

.syntax unified
.cpu cortex-m33
.thumb
.include "block_thrash.inc"

.equ FIFO_WR, 0xd0000054

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word core0_main

.text
.thumb_func
.global core0_main
core0_main:
    @ The ROM echoes each boot word, including the Thumb entry address.
    ldr  r6, =FIFO_WR
    adr  r2, boot_words
    movs r3, #6
1:
    ldr  r0, [r2], #4
    str  r0, [r6]
    ldr  r1, [r6, #4]
    subs r3, #1
    bne  1b
    b    core0_loop

.align 2
boot_words:
    .word 0, 0, 1, 0x20000000, 0x20041000, core1_main
    .pool

core0_loop:
    thrash_loop 256, 0x20078000

.thumb_func
.global core1_main
core1_main:
    thrash_loop 256, 0x20078100
