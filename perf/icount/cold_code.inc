@ Pins performance for code larger than 8 KiB within the decode cache's 32 KiB span.
@ Mainline tags by encoding, so aliases at 8 and 16 KiB must differ.
.set period, 31
.set group_bytes, 8
.if (8192 % (period * group_bytes)) == 0 || (16384 % (period * group_bytes)) == 0
.error "Decode cache aliases must have different encodings"
.endif

    sub sp, #128
    ldr r7, =loop + 1
    bx r7
    .pool

loop:
    .set group, 0
    .rept (24 * 1024 / group_bytes)
    .set slot, group % period
    ldr r0, [sp, #(slot * 4)]
    adds r0, #(slot + 1)
    lsls r0, r0, #(slot + 1)
    str r0, [sp, #(slot * 4)]
    .set group, group + 1
    .endr
    bx r7
