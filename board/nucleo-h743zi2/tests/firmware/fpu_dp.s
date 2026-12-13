.include "fp.inc"
    vcp 556
    vldr d0, operands
    vldr d1, operands+8
    vldr d2, operands+16
    vldr d3, operands+24
    vadd.f64 d4, d0, d1
    vmul.f64 d4, d4, d2
    vdiv.f64 d4, d4, d3
    vsqrt.f64 d5, d4
    vmov r0, s9
    bl hex
    vmov r0, s8
    bl hex
    vmov r0, s11
    bl hex
    vmov r0, s10
    bl digits
    movs r0, #13
    bl putc
    movs r0, #10
    bl putc
    idle

.balign 8
operands: .double 1.25, 3.75, 2.0, 3.0

.include "hex.inc"
