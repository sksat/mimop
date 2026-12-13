.syntax unified
.cpu cortex-m7
.thumb

.section .vectors, "a", %progbits
.word 0x20020000
.word reset

.section .text.reset, "ax", %progbits
.thumb_func
.global reset
reset:
    ldr r0, =0xe000ed88
    mov.w r1, #0x00f00000
    str r1, [r0]
    dsb
    isb
    vmov.f64 d0, #2.0
loop:
    vadd.f64 d1, d0, d0
    vmul.f64 d2, d1, d0
    vdiv.f64 d3, d2, d0
    vsqrt.f64 d4, d3
    vmov.f64 d5, d1
    vfma.f64 d5, d4, d3
    vcvt.s32.f64 s30, d5
    vcvt.f64.s32 d6, s30
    b loop
