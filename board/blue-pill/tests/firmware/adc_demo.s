.include "common.inc"
.equ ADC1, 0x40012400
.equ DMA1, 0x40020000
.text
.global reset
.thumb_func
reset:
    setup 16, 0x2008, 0x200
    ldr r0, =GPIOA
    ldr r1, =0x44444400
    str r1, [r0]
    ldr r0, =RCC
    movs r1, #1
    str r1, [r0, #20]
    ldr r5, =ADC1
    str r1, [r5, #8]
    movs r1, #9
    str r1, [r5, #8]
1:  ldr r1, [r5, #8]
    tst r1, #8
    bne 1b
    movs r1, #5
    str r1, [r5, #8]
2:  ldr r1, [r5, #8]
    tst r1, #4
    bne 2b
    ldr r0, =DMA1
    adds r1, r5, #76
    str r1, [r0, #16]
    ldr r6, =0x20000000
    str r6, [r0, #20]
    movs r1, #2
    str r1, [r0, #12]
    ldr r1, =0x5a1
    str r1, [r0, #8]
    mov r1, #256
    str r1, [r5, #4]
    mov r1, #(1 << 20)
    str r1, [r5, #44]
    movs r1, #32
    str r1, [r5, #52]
    ldr r1, =0x5e0103
    str r1, [r5, #8]
    ldr r2, =0x0aaa0800
3:  ldr r1, [r6]
    cmp r1, r2
    bne 3b
    toggle
4:  b 4b
