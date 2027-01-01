@ RP2350 double-precision coprocessor (DCP, CP4) exercise, step B.
@
@ Runs pico-sdk DCP code over a table of operand records: the canned macros
@ of hardware/dcp_canned.inc.S, the dmul / conversion wrappers of
@ pico_double/double_aeabi_dcp.S and the single-precision wrappers of
@ pico_float/float_aeabi_dcp.S, all taken from the pinned
@ third_party/pico-sdk and assembled (soft-float ABI) by
@ mimop_testkit::firmware::build_pico_sdk_dcp. The wrappers are called by
@ their __wrap_ names (WRAPPER_FUNC_NAME), which an SDK build reaches
@ through the linker's --wrap option.
@
@ interrupted_dmul expands dcp_dmul_m with a call to a saving wrapper after
@ DCP instruction k, standing in for an interrupt handler that pre-empts an
@ engaged DCP; d2iz / fmul / i2d are pre-empted mid-way the same way.
@
@ I/O (written / read by tests/dcp_e2e.rs):
@   IN_BASE:  word 0 = record count N; records at IN_BASE + 16 + 32*i:
@             a (double), b (double), fa (float), fb (float), ia (int), pad
@   OUT_BASE: 64-word record per input (layout in tests/dcp_e2e.rs)
@   r11 = 0x600D600D when finished.

.syntax unified
.cpu cortex-m33
.thumb

#include "hardware/dcp_instr.inc.S"
#include "hardware/dcp_canned.inc.S"

.equ IN_BASE,  0x20008000
.equ OUT_BASE, 0x20018000
.equ DONE,     0x600D600D
.equ REC_IN,   32
.equ REC_OUT,  256

@ Load a / b (doubles) into r0..r3.
.macro args_ab
    ldrd r0, r1, [r8, #0]
    ldrd r2, r3, [r8, #8]
.endm
@ Load fa / fb (floats) into r0 / r1.
.macro args_f
    ldr  r0, [r8, #16]
    ldr  r1, [r8, #20]
.endm

@ Store r0 (and r1) at OUT + off.
.macro out1 off
    str  r0, [r9, #\off]
.endm
.macro out2 off
    str  r0, [r9, #\off]
    str  r1, [r9, #\off + 4]
.endm

@ a × b (a in r4:r5, b in r6:r7) with a call to `inner_dmul` after DCP
@ instruction k = 1..7 of dcp_dmul_m (expanded here with the macro's
@ instruction order; scratch r0-r3, r12, r8, r10 — r8 / r10 saved).
.macro interrupted_dmul k, off
    push {r8, r10}
    @ sdk-expansion dcp_dmul_m r0,r1,r4,r5,r6,r7,r0,r1,r2,r3,r12,r8,r10
    WXUP r4,r5
    .if \k == 1
    bl   inner_dmul
    .endif
    WYUP r6,r7
    .if \k == 2
    bl   inner_dmul
    .endif
    RXMS r0,r1,0
    .if \k == 3
    bl   inner_dmul
    .endif
    RYMS r2,r3,0
    .if \k == 4
    bl   inner_dmul
    .endif
    umull r12,r8,r0,r2
    movs r10,#0
    umlal r8,r10,r0,r3
    umlal r8,r10,r1,r2
    WXMS r12,r8
    .if \k == 5
    bl   inner_dmul
    .endif
    movs r12,#0
    umlal r10,r12,r1,r3
    WXMO r10,r12
    .if \k == 6
    bl   inner_dmul
    .endif
    NRDD
    .if \k == 7
    bl   inner_dmul
    .endif
    RDDM r0,r1
    @ sdk-expansion-end
    pop  {r8, r10}
    out2 \off
.endm

.section .vectors, "ax"
.global dcp_vectors
.align 2
dcp_vectors:
    .word 0x20080000                @ initial SP (top of 520KB SRAM)
    .word reset_handler + 1         @ reset vector (Thumb bit set)

.section .text
.thumb_func
.global reset_handler
reset_handler:
    ldr  r0, =0xE000ED88            @ CPACR
    mov.w r1, #0xF00                @ CP4 + CP5 = 0b11 (full access)
    str  r1, [r0]
    mrc  p4,#0,r0,c0,c0,#1          @ runtime_init.c: clear engaged via RCMP

    ldr  r8, =IN_BASE
    ldr  r10, [r8]                  @ N
    add  r8, r8, #16                @ -> first record
    ldr  r9, =OUT_BASE
1:
    cmp  r10, #0
    bne  2f
    b    9f
2:
    ldrd r4, r5, [r8, #0]           @ a
    ldrd r6, r7, [r8, #8]           @ b

    @ [0..1] __wrap___aeabi_dmul(a, b)
    args_ab
    bl   __wrap___aeabi_dmul
    out2 0
    @ [2..3] inline dcp_dmul_m, operands straight from r4..r7
    push {r10}
    dcp_dmul_m r0,r1,r4,r5,r6,r7,r0,r1,r2,r3,r12,r14,r10
    pop  {r10}
    out2 8
    @ [4..17] a × b pre-empted after DCP instruction k = 1..7 by a saving
    @ __wrap___aeabi_dmul(b, a) call; [18..19] that inner result.
    interrupted_dmul 1, 16
    interrupted_dmul 2, 24
    interrupted_dmul 3, 32
    interrupted_dmul 4, 40
    interrupted_dmul 5, 48
    interrupted_dmul 6, 56
    interrupted_dmul 7, 64

    @ [20..23] int / uint -> double
    ldr  r0, [r8, #24]
    bl   __wrap___aeabi_i2d
    out2 80
    ldr  r0, [r8, #24]
    bl   __wrap___aeabi_ui2d
    out2 88
    @ [24..28] double -> int / uint
    args_ab
    bl   __wrap___aeabi_d2iz
    out1 96
    args_ab
    bl   __wrap___aeabi_d2uiz
    out1 100
    args_ab
    bl   double2int
    out1 104
    args_ab
    bl   double2int_r
    out1 108
    args_ab
    bl   double2uint_r
    out1 112
    @ [29] double -> float, [30..31] float -> double
    args_ab
    bl   __wrap___aeabi_d2f
    out1 116
    args_f
    bl   __wrap___aeabi_f2d
    out2 120

    @ [32..35] single-precision arithmetic
    args_f
    bl   __wrap___aeabi_fadd
    out1 128
    args_f
    bl   __wrap___aeabi_fsub
    out1 132
    args_f
    bl   __wrap___aeabi_frsub
    out1 136
    args_f
    bl   __wrap___aeabi_fmul
    out1 140
    @ [36..40] int <-> float
    ldr  r0, [r8, #24]
    bl   __wrap___aeabi_i2f
    out1 144
    ldr  r0, [r8, #24]
    bl   __wrap___aeabi_ui2f
    out1 148
    args_f
    bl   __wrap___aeabi_f2iz
    out1 152
    args_f
    bl   __wrap___aeabi_f2uiz
    out1 156
    args_f
    bl   float2int
    out1 160
    @ [41] APSR after __wrap___aeabi_cfcmple(fa, fb); [42] __wrap___aeabi_fcmplt(fa, fb);
    @ [43] APSR after fclassify(fa)
    args_f
    bl   __wrap___aeabi_cfcmple
    mrs  r0, apsr
    out1 164
    args_f
    bl   __wrap___aeabi_fcmplt
    out1 168
    args_f
    bl   fclassify
    mrs  r0, apsr
    out1 172

    @ [44] d2iz(a) pre-empted after ADD1
    @ sdk-expansion dcp_double2int_m r0,r4,r5
    WXDC r4,r5
    ADD0
    ADD1
    bl   inner_f
    NTDC
    RDIC r0
    @ sdk-expansion-end
    out1 176
    @ [45] fa × fb pre-empted after RXYH, [46] after WXFM
    ldr  r2, [r8, #16]
    ldr  r3, [r8, #20]
    @ sdk-expansion dcp_fmul_m r0,r2,r3,r0,r1
    WXYU r2,r3
    RXYH r0,r1
    bl   inner_f
    umull r0,r1,r0,r1
    WXFM r0,r1
    NRDF
    RDFM r0
    @ sdk-expansion-end
    out1 180
    ldr  r2, [r8, #16]
    ldr  r3, [r8, #20]
    @ sdk-expansion dcp_fmul_m r0,r2,r3,r0,r1
    WXYU r2,r3
    RXYH r0,r1
    umull r0,r1,r0,r1
    WXFM r0,r1
    bl   inner_f
    NRDF
    RDFM r0
    @ sdk-expansion-end
    out1 184
    @ [47..48] i2d(ia) pre-empted after SUB1
    ldr  r2, [r8, #24]
    @ sdk-expansion dcp_int2double_m r0,r1,r2
    WXIC r2,r2
    ADD0
    SUB1
    bl   inner_f
    NRDD
    RDDS r0,r1
    @ sdk-expansion-end
    out2 188
    @ [49..50] inline dcp_fxprod_m(fa, fb) (exact double product)
    ldr  r2, [r8, #16]
    ldr  r3, [r8, #20]
    dcp_fxprod_m r0,r1,r2,r3,r12,r14
    out2 196
    @ [51] inner_f's result fb + fa (last call)
    @ [52] APSR after a final `PCMP r15` (N = engaged)
    PCMP r15
    mrs  r0, apsr
    out1 208
    args_ab
    dcp_ddiv_m r0,r1,r0,r1,r2,r3,r4,r5,r6,r7,r12
    out2 216
    args_ab
    dcp_dsqrt_m r0,r1,r0,r1,r4,r5,r6,r7,r12
    out2 224
    args_f
    dcp_fdiv_m r0,r0,r1,r4,r5,r6,r7
    out1 232
    args_f
    dcp_fsqrt_m r0,r0,r4,r5,r6,r7
    out1 236

    add  r8, r8, #REC_IN
    add  r9, r9, #REC_OUT
    sub  r10, r10, #1
    b    1b
9:
    ldr  r11, =DONE
    b    .

@ "Interrupt handlers": a saving wrapper call that clobbers the DCP
@ registers unless the wrapper saves them; every core register is
@ preserved (exception stacking + AAPCS callee saves).
.thumb_func
inner_dmul:
    push {r0-r12, lr}
    mov  r0, r6
    mov  r1, r7
    mov  r2, r4
    mov  r3, r5
    bl   __wrap___aeabi_dmul
    str  r0, [r9, #72]
    str  r1, [r9, #76]
    pop  {r0-r12, pc}

.thumb_func
inner_f:
    push {r0-r12, lr}
    ldr  r0, [r8, #20]
    ldr  r1, [r8, #16]
    bl   __wrap___aeabi_fadd
    str  r0, [r9, #204]
    pop  {r0-r12, pc}

.ltorg

