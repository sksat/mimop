.syntax unified
.cpu cortex-m0plus
.thumb
/* Keep ADVREGEN active through calibration and both conversions. */
.equ RCC_IOPENR, 0x40021034
.equ RCC_APBENR1, 0x4002103c
.equ RCC_APBENR2, 0x40021040
.equ GPIOA_MODER, 0x50000000
.equ GPIOA_AFRL, 0x50000020
.equ ADC, 0x40012400
.equ ADC_CCR, 0x40012708
.equ USART2, 0x40004400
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
    ldr r1, =0x20000
    str r1, [r0]
    ldr r0, =RCC_APBENR2
    ldr r1, =0x100000
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    ldr r2, =0xffffff0f
    ands r1, r2
    ldr r2, =0xa0
    orrs r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    ldr r2, =0xffff00ff
    ands r1, r2
    ldr r2, =0x1100
    orrs r1, r2
    str r1, [r0]
    ldr r4, =USART2
    movs r1, #139
    str r1, [r4, #12]
    movs r1, #9
    str r1, [r4]
    ldr r5, =ADC
    ldr r0, =ADC_CCR
    ldr r1, =0x400000
    str r1, [r0]
    ldr r1, =0x10000000
    str r1, [r5, #8]
    ldr r0, =400
delay:
    subs r0, #1
    bne delay
    ldr r1, =0x90000000
    str r1, [r5, #8]
    ldr r2, =0x800
wait_cal:
    ldr r1, [r5]
    tst r1, r2
    beq wait_cal
    movs r1, #0x45
    str r1, [r5, #0x10]
    movs r1, #1
    str r1, [r5, #0x28]
    ldr r1, =0x10000001
    str r1, [r5, #8]
    movs r2, #1
wait_ready:
    ldr r1, [r5]
    tst r1, r2
    beq wait_ready
    ldr r1, =0x10000005
    str r1, [r5, #8]
    bl read_send
    ldr r1, =0x2000
    str r1, [r5]
    ldr r1, =0x2000
    str r1, [r5, #0x28]
    ldr r1, =0x10000005
    str r1, [r5, #8]
    bl read_send
done:
    wfi
    b done
.thumb_func
read_send:
    movs r2, #4
wait_eoc:
    ldr r1, [r5]
    tst r1, r2
    beq wait_eoc
    ldr r6, [r5, #0x40]
    movs r7, #2
send:
    ldr r1, [r4, #0x1c]
    movs r2, #128
    tst r1, r2
    beq send
    movs r1, #255
    ands r1, r6
    str r1, [r4, #0x28]
    lsrs r6, #8
    subs r7, #1
    bne send
    bx lr
