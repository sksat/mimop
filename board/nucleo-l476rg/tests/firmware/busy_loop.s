.include "common.inc"
start
    movs r1, #1
again:
    movs r0, #64
loop:
    adds r1, r1, #3
    lsls r2, r1, #1
    eors r1, r2
    subs r0, r0, #1
    cmp r0, #0
    bne loop
    b again
