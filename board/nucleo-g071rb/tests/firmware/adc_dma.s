.syntax unified
.cpu cortex-m0plus
.thumb
/* Circular DMA observes each completed ADC sequence without CPU polling. */
.equ RCC_AHBENR, 0x40021038
.equ RCC_APBENR2, 0x40021040
.equ ADC, 0x40012400
.equ DMA1, 0x40020000
.equ DMAMUX, 0x40020800
.section .vectors, "a", %progbits
.word 0x20009000
.word reset + 1
.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHBENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_APBENR2
    ldr r1, =0x100000
    str r1, [r0]
    ldr r4, =ADC
    ldr r1, =0x10000000
    str r1, [r4, #8]
    ldr r0, =400
delay:
    subs r0, #1
    bne delay
    ldr r1, =0x90000000
    str r1, [r4, #8]
    ldr r2, =0x800
wait_cal:
    ldr r1, [r4]
    tst r1, r2
    beq wait_cal
    movs r1, #1
    str r1, [r4, #0x28]
    ldr r1, =0x2003
    str r1, [r4, #0x0c]
    ldr r0, =DMAMUX
    movs r1, #5
    str r1, [r0]
    ldr r0, =DMA1
    movs r1, #2
    str r1, [r0, #12]
    ldr r1, =0x40012440
    str r1, [r0, #16]
    ldr r1, =0x20000020
    str r1, [r0, #20]
    ldr r1, =0x5a1
    str r1, [r0, #8]
    ldr r1, =0x10000001
    str r1, [r4, #8]
    movs r2, #1
wait_ready:
    ldr r1, [r4]
    tst r1, r2
    beq wait_ready
    ldr r1, =0x10000005
    str r1, [r4, #8]
sleep:
    wfi
    b sleep
