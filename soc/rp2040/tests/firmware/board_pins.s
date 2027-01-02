@ Reports what the pins of the board show. board/pico/tests/board_pins.rs reads the words.

.syntax unified
.cpu cortex-m0plus
.thumb

.equ BOOTS, 0x20010000              @ counts the starts as long as SRAM keeps its power
.equ CHIP_RESET, 0x20010004
.equ VSYS, 0x20010008               @ ADC3
.equ VBUS, 0x2001000C               @ GPIO24

.section .vectors, "ax"
.align 8
    .word 0x20020000
    .word reset + 1
    .rept 46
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
    ldr r0, =BOOTS
    ldr r1, [r0]
    adds r1, #1
    str r1, [r0]
    ldr r1, =0x40064008             @ CHIP_RESET
    ldr r1, [r1]
    str r1, [r0, #4]
    poke 0x4002400C, 47             @ XOSC STARTUP (1 ms)
    poke 0x40024000, 0xFABAA0
    ldr r0, =0x40024004
1:  ldr r1, [r0]
    asrs r1, #31                    @ STABLE
    beq 1b
    poke 0x40008060, 1 << 11 | 3 << 5   @ clk_adc from the crystal
    poke 0x4000F000, 1 << 0 | 1 << 5 | 1 << 8  @ ADC, IO_BANK0, PADS_BANK0
    poke 0x400140CC, 5              @ GPIO25 is an output of SIO
    poke 0xD0000024, 1 << 25
    poke 0xD0000014, 1 << 25
    poke 0x4004C000, 3 << 12 | 1    @ ADC3
loop:
    poke 0x4004E000, 1 << 2         @ START_ONCE
    ldr r0, =0x4004C000
2:  ldr r1, [r0]
    lsrs r1, #9                     @ READY
    bcc 2b
    ldr r1, [r0, #4]
    ldr r2, =BOOTS
    str r1, [r2, #8]
    ldr r1, =0xD0000004             @ GPIO_IN
    ldr r1, [r1]
    lsrs r1, #24
    movs r3, #1
    ands r1, r3
    str r1, [r2, #12]
    b loop
