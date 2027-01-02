@ Common part of the errata_*.s firmware. Each file defines `start`, and WORKAROUND is 1 in the
@ build that uses the workaround of the datasheet. errata_e2e.rs reads the reported words.

.syntax unified
.cpu cortex-m0plus
.thumb

.equ COUNT, 0x20010000              @ number of reported words, set at the end
.equ REPORT, 0x20010004

.equ RESETS_CLR, 0x4000F000
.equ RESET_USBCTRL, 1 << 24
.equ RESET_PLL_SYS, 1 << 12
.equ RESET_PLL_USB, 1 << 13
.equ XOSC, 0x40024000
.equ PLL_SYS, 0x40028000
.equ PLL_USB, 0x4002C000
.equ CLK_REF_CTRL, 0x40008030
.equ CLK_SYS_CTRL, 0x4000803C
.equ CLK_USB_CTRL, 0x40008054
.equ USB_WAIT, 1500
.equ WATCHDOG, 0x40058000
.equ TIMERAWL, 0x40054028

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

@ Append a register to the report. Reserves r7.
.macro report reg
    stmia r7!, {\reg}
.endm

.macro finish
    ldr r0, =REPORT
    subs r0, r7, r0
    lsrs r0, r0, #2
    ldr r1, =COUNT
    str r0, [r1]
    b .
.endm

@ Clobbers r0 to r2.
.macro delay_us time
    ldr r0, =\time
    bl delay
.endm

.thumb_func
delay:
    ldr r1, =TIMERAWL
    ldr r2, [r1]
    adds r0, r2
1:  ldr r2, [r1]
    subs r2, r0
    bmi 1b
    bx lr

@ clk_ref and clk_sys run from the 12 MHz crystal, TIMER and the watchdog at 1 MHz.
.thumb_func
reset:
    ldr r0, =XOSC
    movs r1, #47                    @ 1 ms (§2.16.3)
    str r1, [r0, #0xC]              @ STARTUP
    ldr r1, =0xFABAA0
    str r1, [r0]
1:  ldr r1, [r0, #4]
    asrs r1, #31                    @ STABLE
    beq 1b
    ldr r0, =CLK_REF_CTRL
    movs r1, #2                     @ the crystal
    str r1, [r0]
    ldr r0, =WATCHDOG + 0x2C
    ldr r1, =1 << 9 | 12            @ ENABLE, CYCLES
    str r1, [r0]
    ldr r7, =REPORT
    ldr r0, =start + 1
    bx r0
.ltorg
