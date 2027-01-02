@ RP2350-E5 (datasheet D.4.1). Aborts DMA channels that chain to other channels.
@ Reports the word of a channel that is never started, then whether two channels that chain to
@ each other still transfer after both are aborted.

.include "errata.inc"

.equ DMA, 0x50000000
.equ AL1_CTRL, 0x10                 @ does not trigger
.equ CHAN_ABORT, 0x464
.equ SOURCE, 0x20008000
.equ TARGET, 0x20008004
.equ UNUSED, 0x20008008
.equ EN, 1
.equ CTRL, EN | 2 << 2 | 0x3F << 17 @ words, unpaced
.equ BUSY, 26

@ Write a channel's registers up to CTRL_TRIG, which starts it if \ctrl has EN.
.macro channel number, count, target, chain, trigger
    li r0, DMA + 0x40 * \number
    li r1, SOURCE
    li r2, \target
    li r3, \count
    stmia r0!, {r1, r2, r3}
    li r1, CTRL | \chain << 13
.if \trigger
    str r1, [r0]
.else
    str r1, [r0, #AL1_CTRL - 0xC]
.endif
.endm

.macro abort_0_and_1 mask
.if WORKAROUND
    li r0, DMA
    li r2, EN
.irp offset, AL1_CTRL, 0x40 + AL1_CTRL
    ldr r1, [r0, #\offset]
    bics r1, r2
    str r1, [r0, #\offset]
.endr
.endif
    li r0, DMA
    movs r1, #\mask
    str r1, [r0, #CHAN_ABORT]
1:  ldr r1, [r0, #CHAN_ABORT]
    cmp r1, #0
    bne 1b
.endm

.macro delay
    movs r1, #200
1:  subs r1, #1
    bne 1b
.endm

.thumb_func
start:
    li r0, 0x40023000               @ RESETS_RESET_CLR
    movs r1, #1 << 2
    str r1, [r0]
    li r0, SOURCE
    li r1, 0x600D
    str r1, [r0]
    movs r1, #0
    str r1, [r0, #UNUSED - SOURCE]

    channel 1, 1, UNUSED, 1, 0
    channel 0, 0x10000, TARGET, 1, 1
    delay
    abort_0_and_1 0b01
    delay
    li r0, UNUSED
    ldr r0, [r0]
    report r0

    channel 1, 0x10000, TARGET, 0, 0
    channel 0, 150, TARGET, 1, 1
    delay
    abort_0_and_1 0b11
    delay
    li r0, DMA
    ldr r1, [r0, #0x0C]
    ldr r2, [r0, #0x4C]
    orrs r1, r2
    ubfx r1, r1, #BUSY, #1
    report r1
    finish
.ltorg
