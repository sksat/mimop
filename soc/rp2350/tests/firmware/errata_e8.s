@ RP2350-E8 (datasheet D.4.2). Channel 0 has nothing to transfer and chains to channel 1.
@ Reports the word that channel 1 copies, first when channel 0 was the last channel to write,
@ then when channel 2 was.

.include "errata.inc"

.equ DMA, 0x50000000
.equ SOURCE, 0x20008000
.equ TARGET, 0x20008004
.equ SCRATCH, 0x20008008
.equ CTRL, 1 | 2 << 2 | 0x3F << 17  @ EN, words, unpaced

.macro channel number, count, target, chain, trigger
    li r0, DMA + 0x40 * \number
    li r1, SOURCE
    li r2, \target
    li r3, \count
    stmia r0!, {r1, r2, r3}
    li r1, CTRL | \chain << 13
.if \trigger
    str r1, [r0]                    @ CTRL_TRIG
.else
    str r1, [r0, #4]                @ AL1_CTRL
.endif
.endm

.macro delay
    movs r1, #50
1:  subs r1, #1
    bne 1b
.endm

.macro chain_to_channel_1
    li r0, TARGET
    movs r1, #0
    str r1, [r0]
    channel 1, 1, TARGET, 1, 0
.if WORKAROUND
    channel 0, 1, SCRATCH, 1, 1     @ a dummy transfer
.else
    channel 0, 0, SCRATCH, 1, 1
.endif
    delay
    li r0, TARGET
    ldr r0, [r0]
    report r0
.endm

.thumb_func
start:
    li r0, 0x40023000               @ RESETS_RESET_CLR
    movs r1, #1 << 2
    str r1, [r0]
    li r0, SOURCE
    li r1, 0x600D
    str r1, [r0]

    channel 0, 1, SCRATCH, 0, 1
    delay
    chain_to_channel_1

    channel 2, 1, SCRATCH, 2, 1
    delay
    chain_to_channel_1
    finish
.ltorg
