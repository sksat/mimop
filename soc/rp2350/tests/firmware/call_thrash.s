@ Pin the fused single-core cost of calls to very short functions that do
@ not fit the block cache. Each call visits two blocks of one or two
@ instructions, so validating a block costs more than running it saves.

.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word core0_main

.text
.thumb_func
.global core0_main
core0_main:
    movs r0, #0
1:
    .set i, 0
    .rept 1536
        bl   .Lfuncs + 4 * i
        .set i, i + 1
    .endr
    b.w  1b

.Lfuncs:
    .rept 1536
        adds r0, #1
        bx   lr
    .endr
