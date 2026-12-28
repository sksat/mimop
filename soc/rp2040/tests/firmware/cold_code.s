@ Pins performance for code larger than 8 KiB within the decode cache's 32 KiB span.
.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "a", %progbits
.word 0x20042000
.word reset + 1

.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    .include "../../../../perf/icount/cold_code.inc"
