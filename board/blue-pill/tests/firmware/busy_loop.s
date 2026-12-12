.syntax unified
.cpu cortex-m3
.thumb

.section .vectors, "a", %progbits
.word 0x20005000
.word reset + 1

.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    movs r1, #1
again:
    movs r0, #64
loop:
    adds r1, r1, #3
    eor.w r1, r1, r1, lsl #1
    subs r0, r0, #1
    cmp r0, #0
    bne loop
    b again
