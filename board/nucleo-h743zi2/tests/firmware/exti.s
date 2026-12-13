.equ B1_IRQ, 1
.include "common.inc"
    vcp 556
    ldr r0, =GPIOB
    movs r1, #1
    str r1, [r0]
    ldr r0, =GPIOC
    movs r1, #0
    str r1, [r0]
    ldr r0, =RCC
    movs r1, #2
    str r1, [r0, #0xf4]
    ldr r0, =0x58000414
    movs r1, #0x20
    str r1, [r0]
    ldr r0, =0x58000000
    mov r1, #8192
    str r1, [r0]
    str r1, [r0, #128]
    ldr r0, =0xe000e104
    mov r1, #256
    str r1, [r0]
    idle
.thumb_func
exti_irq:
    ldr r0, =0x58000088
    mov r1, #8192
    str r1, [r0]
    ldr r0, =GPIOB
    ldr r1, [r0, #20]
    eor r1, #1
    str r1, [r0, #20]
    movs r0, #'B'
    b putc
