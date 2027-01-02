@ RP2350-E1 (datasheet D.9.1). A sprite sampler uses OVERF0 to discard samples outside a texture
@ that is 16 texels wide. Reports one bit per discarded sample.

.include "errata.inc"

.equ INTERP0, 0xD0000080
.equ CTRL_LANE0, 0x2C
.equ OVERF0, 23
.equ SAMPLES, 5

.align 2
samples:                            @ u in 16.16 fixed point
    .word 0x00000000                @ 0
    .word 0x00038000                @ 3.5
    .word 0x000F0001                @ just above 15
    .word 0x00100000                @ 16, outside
    .word 0x00124000                @ 18.25, outside

.thumb_func
start:
    li r4, INTERP0
    li r0, 16 | 3 << 10             @ SHIFT = 16, MASK_MSB = 3: the texel index
    str r0, [r4, #CTRL_LANE0]
    ldr r5, =samples
    movs r6, #0
    movs r7, #0
1:  ldr r0, [r5, r6, lsl #2]
    str r0, [r4]                    @ ACCUM0
.if WORKAROUND
    lsrs r1, r0, #20                @ the bits of ACCUM0 above the index
    it ne
    movne r1, #1
.else
    ldr r1, [r4, #CTRL_LANE0]
    ubfx r1, r1, #OVERF0, #1
.endif
    lsls r1, r6
    orrs r7, r1
    adds r6, #1
    cmp r6, #SAMPLES
    bne 1b
    report r7
    finish
.ltorg
