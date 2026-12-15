    ldr r2, =0x20000000
    movs r1, #1
again:
    movs r0, #64
loop:
    adds r1, r1, #3
    eor.w r1, r1, r1, lsl #1
    str r1, [r2]
    ldr r1, [r2]
    subs r0, r0, #1
    cmp r0, #0
    bne loop
    b again
