.syntax unified
.cpu cortex-m7
.fpu fpv5-d16
.thumb
.equ RCC, 0x58024400
.equ PWR, 0x58024800
.equ GPIOB, 0x58020400
.equ GPIOC, 0x58020800
.equ GPIOD, 0x58020c00
.equ USART3, 0x40004800

.section .vectors,"a",%progbits
.word 0x20020000, reset
.space 2*4
.word memmanage
.weak memmanage
.space 10*4
.word systick
.space 28*4
.word tim_irq
.space 10*4
.word usart_irq
.ifdef B1_IRQ
.word exti_irq
.endif
.ifdef DMA_IRQ
.space 16*4
.word dma_irq
.endif
.weak systick, usart_irq, tim_irq

.macro vcp brr, cr1=13
    ldr r0, =RCC
    movs r1, #14
    str r1, [r0, #0xe0]
    mov r1, #(1<<18)
    str r1, [r0, #0xe8]
    ldr r0, =GPIOD
    ldr r1, =0xfffaffff
    str r1, [r0]
    movs r1, #0x77
    str r1, [r0, #0x24]
    ldr r0, =USART3
    movw r1, #\brr
    str r1, [r0, #12]
    movs r1, #\cr1
    str r1, [r0]
.endm

.macro idle
1:  wfi
    b 1b
.endm

.text
.thumb_func
putc:
    ldr r1, =USART3
1:  ldr r2, [r1, #0x1c]
    tst r2, #128
    beq 1b
    str r0, [r1, #0x28]
    bx lr

.thumb_func
puts:
    push {r4,lr}
    mov r4, r0
1:  ldrb r0, [r4], #1
    cbz r0, 2f
    bl putc
    b 1b
2:  pop {r4,pc}

.global reset
.thumb_func
reset:
