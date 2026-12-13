.include "common.inc"
    ldr r4, =0xe000ed00
    ldr r5, =0xe000ef00
    movs r0, #0
    bl invalidate
    ldr r1, [r4, #0x14]
    orr r1, #(1<<17)
    str r1, [r4, #0x14]
    dsb
    isb
    str r0, [r4, #0x84]
    dsb
    ldr r1, [r4, #0x80]
    @ PM0253 CCSIDR encodes the last index in each dimension.
    ubfx r2, r1, #13, #15
sets:
    ubfx r3, r1, #3, #10
ways:
    lsl r6, r2, #5
    orr r6, r6, r3, lsl #30
    str r6, [r5, #0x60]
    subs r3, #1
    bpl ways
    subs r2, #1
    bpl sets
    dsb
    ldr r1, [r4, #0x14]
    orr r1, #(1<<16)
    str r1, [r4, #0x14]
    dsb
    isb
    vcp 556
    ldr r0, =banner
    bl puts
    @ Warm the same AXI SRAM address with "movs r0,'A'; bx lr".
    ldr r6, =0x24000000
    adds r7, r6, #1
    ldr r1, =0x47702041
    str r1, [r6]
    bl invalidate
    blx r7
    cmp r0, #'A'
    bne fail
    movw r1, #0x2042
    strh r1, [r6]
    bl invalidate
    blx r7
    bl putc
fail:
    idle
.thumb_func
invalidate:
    dsb
    isb
    movs r0, #0
    str r0, [r5, #0x50]
    dsb
    isb
    bx lr
.section .rodata
banner: .asciz "cache\r\n"
