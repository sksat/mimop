.syntax unified
.cpu cortex-m0plus
.thumb
.equ RCC_AHBENR, 0x40021038
.equ RCC_APBENR1, 0x4002103c
.equ RCC_APBENR2, 0x40021040
.equ ADC, 0x40012400
.equ TIM2, 0x40000000
.equ DMA1, 0x40020000
.equ DMAMUX, 0x40020800
.equ BUFFER, 0x20000040
.section .vectors,"a",%progbits
.word 0x20009000, reset + 1
.section .text.reset,"ax",%progbits
.macro write addr, value
    ldr r0, =\addr
    ldr r1, =\value
    str r1, [r0]
.endm
.macro idle
9:  wfi
    b 9b
.endm
.thumb_func
.global reset
reset:
    ldr r4, =ADC
    write RCC_AHBENR, 1
    write RCC_APBENR1, 1
    write RCC_APBENR2, 0x100000
    write ADC+8, 0x10000000
    ldr r0, =4000
1:  subs r0, #1
    bne 1b
    write ADC+8, 0x90000000
2:  ldr r0, [r4]
    ldr r2, =0x800
    tst r0, r2
    beq 2b
    ldr r0, =400
5:  subs r0, #1
    bne 5b
    write ADC+8, 0x10000001
4:  ldr r0, [r4]
    movs r2, #1
    tst r0, r2
    beq 4b
    write ADC+0x28, 7
    write ADC+0x0c, 0x883
    write DMAMUX, 5
    write DMA1+0x10, ADC+0x40
    write DMA1+0x14, BUFFER
    write DMA1+0x0c, 3
    write DMA1+8, 0x5a1
    write TIM2+0x04, 0x20
    write TIM2+0x2c, 99
    write TIM2, 1
    write ADC+8, 0x10000001
3:  ldr r0, [r4]
    movs r2, #1
    tst r0, r2
    beq 3b
    write ADC+8, 0x10000005
    idle
