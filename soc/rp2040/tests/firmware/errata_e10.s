@ RP2040-E10 (datasheet B.2.2). Checks a value for DIV of the ROSC, with BADWRITE after writing
@ it or by its range before. Reports 1 because it is invalid.

.include "errata.inc"

.equ ROSC, 0x40060000
.equ DIV, 0x10
.equ STATUS, 0x18
.equ BADWRITE, 1 << 24
.equ DIV_PASS, 0xAA0

.thumb_func
start:
    ldr r4, =ROSC
    ldr r1, =0x123
.if WORKAROUND                      @ valid values are DIV_PASS + 0 to 31
    ldr r0, =DIV_PASS
    subs r0, r1, r0
    lsrs r0, #5
    subs r1, r0, #1
    sbcs r0, r1
.else
    str r1, [r4, #DIV]
    ldr r0, [r4, #STATUS]
    lsls r0, #7
    lsrs r0, #31
.endif
    report r0
    finish
.ltorg
