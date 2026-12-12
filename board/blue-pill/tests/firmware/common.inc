.syntax unified
.cpu cortex-m3
.thumb

.equ RCC,       0x40021000
.equ GPIOA,     0x40010800
.equ GPIOC,     0x40011000
.equ USART1,    0x40013800
.equ SYST_CSR,  0xe000e010
.equ PC13,      1 << 13

.section .vectors, "a", %progbits
.word 0x20005000, reset

.macro setup brr, control, afio=0
    ldr r0, =RCC
    ldr r1, =((1 << 14) | (1 << 4) | (1 << 2) | \afio)
    str r1, [r0, #0x18]
    ldr r0, =GPIOC
    ldr r1, =0x44244444 @ PC13 sinks LED current at the lowest output speed
    str r1, [r0, #4]
    ldr r0, =GPIOA
    ldr r1, =0x444444a4 @ PA9 AF push-pull, PA10 floating
    str r1, [r0, #4]
    ldr r4, =USART1
    ldr r1, =\brr
    str r1, [r4, #8]
    ldr r1, =\control
    str r1, [r4, #12]
.endm

.macro print_line
    ldr r5, =message
next_byte:
    ldrb r2, [r5], #1
    cbz r2, wait_tc
wait_txe:
    ldr r1, [r4]
    tst r1, #(1 << 7)
    beq wait_txe
    str r2, [r4, #4]
    b next_byte
wait_tc:
    ldr r1, [r4]
    tst r1, #(1 << 6)
    beq wait_tc
.endm

.macro systick reload, control
    ldr r4, =SYST_CSR
    ldr r1, =\reload
    str r1, [r4, #4]
    movs r1, #0
    str r1, [r4, #8]
    movs r1, #\control
    str r1, [r4]
.endm

.macro toggle
    ldr r0, =GPIOC
    ldr r1, [r0, #12]
    eor r1, r1, #PC13
    str r1, [r0, #12]
.endm
