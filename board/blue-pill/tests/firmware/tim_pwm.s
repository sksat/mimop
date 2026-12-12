.include "common.inc"
.equ TIM2, 0x40000000
.org (16+28)*4
.word update
.text
.global reset
.thumb_func
reset:
    setup 16, 0
    ldr r1, =0x444444aa
    str r1, [r0]
    ldr r0, =RCC
    mov r1, #(4 << 8)
    str r1, [r0, #4]
    movs r1, #1
    str r1, [r0, #28]
    ldr r0, =0xe000e100
    mov r1, #(1 << 28)
    str r1, [r0]
    ldr r0, =TIM2
    movs r1, #99
    str r1, [r0, #44]
    movs r1, #25
    str r1, [r0, #52]
    movs r1, #75
    str r1, [r0, #56]
    movw r1, #0x6060
    str r1, [r0, #24]
    movs r1, #17
    str r1, [r0, #32]
    movs r1, #1
    str r1, [r0, #12]
    str r1, [r0]
idle:
    wfi
    b idle
.thumb_func
update:
    ldr r0, =TIM2
    movs r1, #0
    str r1, [r0, #16]
    toggle
    bx lr
