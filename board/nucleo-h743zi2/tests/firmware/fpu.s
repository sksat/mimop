.include "fp.inc"
    vcp 556
    ldr r0, =0xc0200000
    ldr r1, =0x3fa00000
    vmov s0, r0
    vmov s1, r1
    vrinta.f32 s2, s0
    cmp r0, r0
    vseleq.f32 s3, s2, s1
    vmaxnm.f32 s4, s2, s1
    vcvta.s32.f32 s5, s0
    vpush {d0}
    vpop {d3}
    vmov r0, s2
    bl hex
    vmov r0, s3
    bl hex
    vmov r0, s4
    bl hex
    vmov r0, s5
    bl hex
    vmov r0, s6
    bl hex
    vmov r0, s7
    bl digits
    movs r0, #13
    bl putc
    movs r0, #10
    bl putc
    idle

.include "hex.inc"
