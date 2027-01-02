@ Sends "hello" on UART1 (GP4) at 115200 baud, and prints what arrives on GP5 on UART0.
.syntax unified
.cpu cortex-m33
.thumb

.section .vectors, "ax"
.align 7
    .word 0x20020000
    .word reset + 1
    .rept 14
    .word fault + 1
    .endr

.text
.thumb_func
fault:
    b .

.macro poke address, value
    ldr r0, =\address
    ldr r1, =\value
    str r1, [r0]
.endm

.macro uart base
    poke \base + 0x24, 81           @ IBRD and FBRD for 150 MHz
    poke \base + 0x28, 24
    poke \base + 0x2c, 0x70         @ LCR_H: 8N1, FIFO
    poke \base + 0x30, 0x301        @ CR
.endm

.thumb_func
reset:
    poke 0x40010048, 1 << 11        @ clk_peri from clk_sys
    poke 0x40023000, 1 << 6 | 1 << 9 | 1 << 26 | 1 << 27
    ldr r0, =0x40023000             @ IO_BANK0, PADS_BANK0, UART0, UART1
    mov r1, #0
    str r1, [r0]
    poke 0x40038014, 0x50           @ GPIO4 and GPIO5: input enabled, no isolation
    poke 0x40038018, 0x50
    poke 0x40028024, 2
    poke 0x4002802c, 2
    uart 0x40070000
    uart 0x40078000

    movw r0, #5000                  @ Until the other board listens.
1:  subs r0, #1
    bne 1b
    ldr r4, =0x40070000
    ldr r5, =0x40078000
    ldr r2, =message
2:  ldrb r0, [r2], #1
    cbz r0, forward
    str r0, [r5]
    b 2b

forward:
    ldr r0, [r5, #0x18]             @ FR
    tst r0, #1 << 4                 @ RXFE
    bne forward
    ldr r0, [r5]
    str r0, [r4]
    b forward

message:
    .asciz "hello\n"
