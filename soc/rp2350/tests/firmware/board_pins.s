@ Reports what the pins of the board show. board/pico2/tests/board_pins.rs reads the words.

.syntax unified
.cpu cortex-m33
.thumb

.equ BOOTS, 0x20010000              @ counts the starts as long as SRAM keeps its power
.equ CHIP_RESET, 0x20010004
.equ VSYS, 0x20010008               @ ADC3
.equ VBUS, 0x2001000C               @ GPIO24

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

.thumb_func
reset:
    ldr r4, =BOOTS
    ldr r1, [r4]
    adds r1, #1
    str r1, [r4]
    ldr r1, =0x4010002C             @ CHIP_RESET
    ldr r1, [r1]
    str r1, [r4, #4]
    poke 0x4004800C, 47             @ XOSC STARTUP (1 ms)
    poke 0x40048000, 0xFABAA0
    ldr r0, =0x40048004
1:  ldr r1, [r0]
    cmp r1, #0                      @ STABLE
    bge 1b
    poke 0x4001006C, 1 << 11 | 3 << 5   @ clk_adc from the crystal
    poke 0x40023000, 1 << 0 | 1 << 6 | 1 << 9  @ ADC, IO_BANK0, PADS_BANK0
    poke 0x40038064, 1 << 6         @ GPIO24: input enabled, no isolation
    poke 0x40038068, 0              @ GPIO25: no isolation
    poke 0x40038078, 0              @ GPIO29: no pull, no isolation
    poke 0x400280CC, 5              @ GPIO25 is an output of SIO
    poke 0xD0000038, 1 << 25
    poke 0xD0000018, 1 << 25
    poke 0x400A0000, 3 << 12 | 1    @ ADC3
loop:
    poke 0x400A2000, 1 << 2         @ START_ONCE
    ldr r0, =0x400A0000
2:  ldr r1, [r0]
    lsls r1, #23                    @ READY
    bpl 2b
    ldr r1, [r0, #4]
    str r1, [r4, #8]
    ldr r1, =0xD0000004             @ GPIO_IN
    ldr r1, [r1]
    ubfx r1, r1, #24, #1
    str r1, [r4, #12]
    b loop
