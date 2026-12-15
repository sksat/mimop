.include "common.inc"
    vcp 556
    ldr r0, =0xe000ed24
    mov r1, #65536
    str r1, [r0]
    ldr r0, =0xe000ed94
    movs r1, #16
    str r1, [r0,#8]
    ldr r1, =0x1000873f
    str r1, [r0,#12]
    @ Thread code and stack need explicit unprivileged access.
    ldr r1, =0x08000011
    str r1, [r0,#8]
    ldr r1, =0x06000029
    str r1, [r0,#12]
    ldr r1, =0x20000012
    str r1, [r0,#8]
    ldr r1, =0x13000021
    str r1, [r0,#12]
    movs r1, #5
    str r1, [r0]
    ldr r0, =0x24000000
    movs r1, #1
    msr control, r1
    isb
    ldr r2, [r0]
    movs r0, #10
    bl putc
    idle
.thumb_func
memmanage:
    push {r4,lr}
    ldr r4, =0xe000ed28
    ldr r0, [r4]
    bl hex
    ldr r0, [r4,#12]
    bl digits
    movs r0, #0
    msr control, r0
    ldr r0, [sp,#32]
    adds r0, #2
    str r0, [sp,#32]
    pop {r4,pc}
.include "hex.inc"
