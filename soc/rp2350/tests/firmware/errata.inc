@ Common part of the errata_*.s firmware. Each file defines `start`, and WORKAROUND is 1 in the
@ build that uses the workaround of the datasheet. errata_e2e.rs reads the reported words.

.syntax unified
.cpu cortex-m33
.thumb

.equ COUNT, 0x20010000              @ number of reported words, set at the end
.equ REPORT, 0x20010004

.section .vectors, "ax"
.align 7
    .word 0x20020000
    .word reset + 1
    .rept 14
    .word fault + 1
    .endr

.text
.ifndef OWN_FAULT                   @ the firmware has its own fault handler
.thumb_func
fault:
    b .
.endif

.macro li reg, value
    movw \reg, #:lower16:(\value)
    movt \reg, #:upper16:(\value)
.endm

@ Append a register to the report. Reserves r11.
.macro report reg
    str \reg, [r11], #4
.endm

.macro finish
    li r0, REPORT
    sub r0, r11, r0
    lsrs r0, r0, #2
    li r1, COUNT
    str r0, [r1]
    b .
.endm

.thumb_func
reset:
    li r11, REPORT
    b start
