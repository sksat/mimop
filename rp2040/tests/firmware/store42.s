@ Self-contained firmware: stores 42 to 0x20010000, then loops forever.
@ No register pre-initialization needed.

.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000        @ Initial SP
    .word reset_handler + 1 @ Reset vector (Thumb bit)

.section .text
.thumb_func
.global reset_handler
reset_handler:
    movs r0, #42
    ldr  r1, =0x20010000
    str  r0, [r1, #0]
    b    .

.pool
