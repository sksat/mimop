.syntax unified
.cpu cortex-m4
.thumb

.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1

.section .text
.thumb_func
reset:
    ldr r0, =0x50000518
    movs r1, #0x40
    str r1, [r0]
    ldr r0, =0x5000050c
    str r1, [r0]
loop:
    b loop
