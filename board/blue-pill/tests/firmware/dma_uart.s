.include "common.inc"
.equ DMA1, 0x40020000
.org (16+14)*4
.word complete
.text
.global reset
.thumb_func
reset:
    setup 16, 0x2008
    movs r1, #128
    str r1, [r4, #20]
    ldr r0, =RCC
    movs r1, #1
    str r1, [r0, #20]
    ldr r0, =0xe000e100
    mov r1, #(1 << 14)
    str r1, [r0]
    ldr r0, =DMA1
    ldr r1, =message
    str r1, [r0, #80]
    adds r1, r4, #4
    str r1, [r0, #76]
    movs r1, #5
    str r1, [r0, #72]
    movs r1, #0x93
    str r1, [r0, #68]
idle:
    wfi
    b idle
.thumb_func
complete:
    ldr r0, =DMA1
    mov r1, #(1 << 12)
    str r1, [r0, #4]
    toggle
    bx lr
message:
    .ascii "DMA!\n"
