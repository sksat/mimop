.syntax unified
.cpu cortex-m4
.thumb
.equ RCC_AHB1ENR, 0x40023830
.equ RCC_APB1ENR, 0x40023840
.equ GPIOA_MODER, 0x40020000
.equ GPIOA_AFRL, 0x40020020
.equ TIM2, 0x40000000
.equ USART2, 0x40004400
.equ NVIC_ISER0, 0xe000e100
.equ LAST, 0x20000000

.section .vectors, "a", %progbits
.word 0x20020000
.word reset + 1
.org (16 + 28) * 4
.word tim2_isr + 1

.section .text, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =RCC_AHB1ENR
    movs r1, #1
    str r1, [r0]
    ldr r0, =RCC_APB1ENR
    ldr r1, =((1 << 17) | 1)
    str r1, [r0]
    ldr r0, =GPIOA_AFRL
    ldr r1, [r0]
    ldr r2, =0xf0f
    bic r1, r1, r2
    ldr r2, =0x701
    orr r1, r1, r2
    str r1, [r0]
    ldr r0, =GPIOA_MODER
    ldr r1, [r0]
    bic r1, r1, #0x33
    orr r1, r1, #0x22
    str r1, [r0]
    ldr r0, =USART2
    movs r1, #0x8b
    str r1, [r0, #8]
    ldr r1, =0x2008
    str r1, [r0, #12]
    ldr r0, =TIM2
    ldr r1, =0xffffffff
    str r1, [r0, #44]
    movs r1, #1
    str r1, [r0, #24]
    str r1, [r0, #20]
    movs r1, #0
    str r1, [r0, #16]
    movs r1, #0xb
    str r1, [r0, #32]
    movs r1, #2
    str r1, [r0, #12]
    movs r1, #1
    str r1, [r0]
    ldr r0, =LAST
    movs r1, #0
    str r1, [r0]
    ldr r0, =NVIC_ISER0
    ldr r1, =(1 << 28)
    str r1, [r0]
1:  wfi
    b 1b

.thumb_func
tim2_isr:
    push {r4-r7, lr}
    ldr r4, =TIM2
    ldr r5, [r4, #52]
    ldr r6, =LAST
    ldr r7, [r6]
    str r5, [r6]
    cbz r7, done
    subs r5, r5, r7
    ldr r6, =USART2
    movs r7, #4
hex_loop:
    lsrs r0, r5, #12
    and r0, r0, #15
    cmp r0, #10
    ite lo
    addlo r0, r0, #48
    addhs r0, r0, #55
    bl send_char
    lsls r5, r5, #4
    subs r7, r7, #1
    bne hex_loop
    movs r0, #10
    bl send_char
done:
    pop {r4-r7, pc}
send_char:
    ldr r1, [r6]
    tst r1, #128
    beq send_char
    str r0, [r6, #4]
    bx lr
