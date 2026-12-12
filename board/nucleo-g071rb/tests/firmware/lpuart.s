.syntax unified
.cpu cortex-m0plus
.thumb
/* AF6 selects LPUART1 on the VCP pads while USART2 remains disabled. */
.equ RCC_IOPENR, 0x40021034
.equ RCC_APBENR1, 0x4002103c
.equ GPIOA_MODER, 0x50000000
.equ GPIOA_AFRL, 0x50000020
.equ LPUART1, 0x40008000
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_IOPENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_APBENR1
    ldr r1, =0x100000
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =0xffffff0f
    ands r1, r2
    movs r2, #0xa0
    orrs r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    ldr r2, =0xffff00ff
    ands r1, r2
    ldr r2, =0x6600
    orrs r1, r2
    str r1, [r0]
    ldr r4, =LPUART1
    ldr r1, =426667
    str r1, [r4, #12]
    movs r1, #13
    str r1, [r4]
    movs r5, #76
    bl send
    movs r5, #80
    bl send
    movs r2, #32
wait_rx:
    ldr r1, [r4, #0x1c]
    tst r1, r2
    beq wait_rx
    ldr r5, [r4, #0x24]
    bl send
done:
    wfi
    b done
.thumb_func
send:
    movs r2, #128
wait_tx:
    ldr r1, [r4, #0x1c]
    tst r1, r2
    beq wait_tx
    str r5, [r4, #0x28]
    bx lr
