.syntax unified
.cpu cortex-m7
.thumb

.section .vectors, "a", %progbits
.word 0x20020000
.word reset

.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
.include "mem_loop.inc"
