@ Pin the fused single-core cost of code that does not fit the block cache.
@ 512 functions make about 2048 blocks for 1024 slots, visited in turn, so
@ building every missing block would run each one only once.

.syntax unified
.cpu cortex-m33
.thumb
.include "block_thrash.inc"

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word core0_main

.text
.thumb_func
.global core0_main
core0_main:
    thrash_loop 512, 0x20078000
