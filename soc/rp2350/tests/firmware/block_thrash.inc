.macro thrash_loop count, data
    ldr  r5, =\data
    movs r0, #1
    movs r3, #7

    b.w  .Lcalls\@
    .pool

.Lcalls\@:
    .set i, 0
    .rept \count
        bl .Lfuncs\@ + 64 * i
        .set i, i + 1
    .endr
    b.w  .Lcalls\@

    .balign 64
.Lfuncs\@:
    .set i, 0
    .rept \count
        .set slot, 4 * (i % 32)
        push {r4, lr}
        ldr  r1, [r5, #slot]
        adds r0, r0, r1
        eors r1, r0
        lsls r4, r1, #29
        bmi  1f
        adds r1, #3
        str  r1, [r5, #slot]
1:
        ldr.w r2, [r5, #(slot + 128)]
        add.w r2, r2, r1, lsl #2
        str.w r2, [r5, #(slot + 128)]
        mul  r4, r2, r3
        eors r0, r4
        adds r0, #1
        pop  {r4, pc}
        .balign 64
        .set i, i + 1
    .endr
.endm
