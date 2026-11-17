@ RP2350 double-precision coprocessor (DCP, CP4) exercise — Phase R-4 coproc
@ Step 3 (DCP step B: dmul, conversions, single precision).
@
@ Runs the pico-sdk DCP routines over a table of operand records: the
@ canned macros of `hardware_dcp/dcp_canned.inc.S` (vendored verbatim in
@ pico_sdk_dcp/, BSD-3-Clause, pico-sdk 2.3) and the wrappers of
@ `pico_double/double_aeabi_dcp.S` (__aeabi_dmul, __aeabi_i2d / ui2d /
@ d2iz / d2uiz / d2f, double2int, double2int_r, double2uint_r) and
@ `pico_float/float_aeabi_dcp.S` (__aeabi_fadd / fsub / frsub / fmul /
@ f2d / i2f / ui2f / f2iz / f2uiz, float2int, __aeabi_cfcmple,
@ __aeabi_fcmplt, fclassify), reproduced below with only the section /
@ function-label helpers of `pico/asm_helper.S` replaced by local macros
@ and the C preprocessor conditionals resolved for the soft-float ABI
@ (`#if defined(__ARM_PCS_VFP)` blocks dropped, `#else` arms kept):
@
@   Copyright (c) 2024 Raspberry Pi (Trading) Ltd.
@   SPDX-License-Identifier: BSD-3-Clause
@
@ The SDK keeps two identical copies of `saving_func` / generic state
@ save/restore (one per file, "todo factor out save/restore (there is a
@ copy in double code)"); one copy serves both excerpts here. The one
@ assembler workaround is the `PCMP apsr_nzcv` redefinition below.
@
@ It also pre-empts in-flight canned sequences with calls to the saving
@ wrappers (the SDK's engaged-flag protocol, as an interrupt handler would).
@
@ I/O (written / read by tests/dcp_e2e.rs):
@   IN_BASE:  word 0 = record count N; records at IN_BASE + 16 + 32*i:
@             a (double), b (double), fa (float), fb (float), ia (int), pad
@   OUT_BASE: 64-word record per input (layout in tests/dcp_e2e.rs)
@   r11 = 0x600D600D when finished.

.syntax unified
.cpu cortex-m33
.thumb

.include "pico_sdk_dcp/dcp_instr.inc.S"
.include "pico_sdk_dcp/dcp_canned.inc.S"

@ binutils 2.47 rejects `mrc2 ..., apsr_nzcv` (it accepts the MRC form);
@ `mrc2 p4,#0,r15,c0,c0,#1` is the identical encoding (FE10 F430).
.purgem PCMP
.macro PCMP rt
 .ifc \rt,apsr_nzcv
  mrc2 p4,#0,r15,c0,c0,#1
 .else
  mrc2 p4,#0,\rt,c0,c0,#1
 .endif
.endm

@ Stand-ins for pico/asm_helper.S.
.macro regular_func x
.global \x
.type \x,%function
.thumb_func
\x:
.endm
.macro wrapper_func x
regular_func \x
.endm
.macro double_section name
.section .text.\name, "ax"
.endm
.macro double_wrapper_section func
double_section \func
.endm
.macro float_section name
.section .text.\name, "ax"
.endm
.macro float_wrapper_section func
float_section \func
.endm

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
    pop  {r8, r10}
    out2 \off
.endm

.section .vectors, "ax"
.align 2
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

    @ [0..1] __aeabi_dmul(a, b)
    args_ab
    bl   __aeabi_dmul
    out2 0
    @ [2..3] inline dcp_dmul_m, operands straight from r4..r7
    push {r10}
    dcp_dmul_m r0,r1,r4,r5,r6,r7,r0,r1,r2,r3,r12,r14,r10
    pop  {r10}
    out2 8
    @ [4..17] a × b pre-empted after DCP instruction k = 1..7 by a saving
    @ __aeabi_dmul(b, a) call; [18..19] that inner result.
    interrupted_dmul 1, 16
    interrupted_dmul 2, 24
    interrupted_dmul 3, 32
    interrupted_dmul 4, 40
    interrupted_dmul 5, 48
    interrupted_dmul 6, 56
    interrupted_dmul 7, 64

    @ [20..23] int / uint -> double
    ldr  r0, [r8, #24]
    bl   __aeabi_i2d
    out2 80
    ldr  r0, [r8, #24]
    bl   __aeabi_ui2d
    out2 88
    @ [24..28] double -> int / uint
    args_ab
    bl   __aeabi_d2iz
    out1 96
    args_ab
    bl   __aeabi_d2uiz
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
    bl   __aeabi_d2f
    out1 116
    args_f
    bl   __aeabi_f2d
    out2 120

    @ [32..35] single-precision arithmetic
    args_f
    bl   __aeabi_fadd
    out1 128
    args_f
    bl   __aeabi_fsub
    out1 132
    args_f
    bl   __aeabi_frsub
    out1 136
    args_f
    bl   __aeabi_fmul
    out1 140
    @ [36..40] int <-> float
    ldr  r0, [r8, #24]
    bl   __aeabi_i2f
    out1 144
    ldr  r0, [r8, #24]
    bl   __aeabi_ui2f
    out1 148
    args_f
    bl   __aeabi_f2iz
    out1 152
    args_f
    bl   __aeabi_f2uiz
    out1 156
    args_f
    bl   float2int
    out1 160
    @ [41] APSR after __aeabi_cfcmple(fa, fb); [42] __aeabi_fcmplt(fa, fb);
    @ [43] APSR after fclassify(fa)
    args_f
    bl   __aeabi_cfcmple
    mrs  r0, apsr
    out1 164
    args_f
    bl   __aeabi_fcmplt
    out1 168
    args_f
    bl   fclassify
    mrs  r0, apsr
    out1 172

    @ [44] d2iz(a) pre-empted after ADD1
    WXDC r4,r5
    ADD0
    ADD1
    bl   inner_f
    NTDC
    RDIC r0
    out1 176
    @ [45] fa × fb pre-empted after RXYH, [46] after WXFM
    ldr  r2, [r8, #16]
    ldr  r3, [r8, #20]
    WXYU r2,r3
    RXYH r0,r1
    bl   inner_f
    umull r0,r1,r0,r1
    WXFM r0,r1
    NRDF
    RDFM r0
    out1 180
    ldr  r2, [r8, #16]
    ldr  r3, [r8, #20]
    WXYU r2,r3
    RXYH r0,r1
    umull r0,r1,r0,r1
    WXFM r0,r1
    bl   inner_f
    NRDF
    RDFM r0
    out1 184
    @ [47..48] i2d(ia) pre-empted after SUB1
    ldr  r2, [r8, #24]
    WXIC r2,r2
    ADD0
    SUB1
    bl   inner_f
    NRDD
    RDDS r0,r1
    out2 188
    @ [49..50] inline dcp_fxprod_m(fa, fb) (exact double product)
    ldr  r2, [r8, #16]
    ldr  r3, [r8, #20]
    dcp_fxprod_m r0,r1,r2,r3,r12,r14
    out2 196
    @ [51] inner_f's result fb + fa (last call)
    @ [52] APSR after a final `PCMP apsr_nzcv` (N = engaged)
    PCMP apsr_nzcv
    mrs  r0, apsr
    out1 208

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
    bl   __aeabi_dmul
    str  r0, [r9, #72]
    str  r1, [r9, #76]
    pop  {r0-r12, pc}

.thumb_func
inner_f:
    push {r0-r12, lr}
    ldr  r0, [r8, #20]
    ldr  r1, [r8, #16]
    bl   __aeabi_fadd
    str  r0, [r9, #204]
    pop  {r0-r12, pc}

.ltorg

@ ====================================================================
@ Excerpt of pico-sdk src/rp2_common/pico_double/double_aeabi_dcp.S
@ (Copyright (c) 2024 Raspberry Pi (Trading) Ltd., BSD-3-Clause).
@ ====================================================================

// ============== STATE SAVE AND RESTORE ===============

.macro saving_func type func, opt_label1='-', opt_label2='-'
  // Note we are usually 32-bit aligned already at this point, as most of the
  // function bodies contain exactly two 16-bit instructions: bmi and bx lr.
  // We want the PCMP word-aligned.
.p2align 2
  // When the engaged flag is set, branch back here to invoke save routine and
  // hook lr with the restore routine, then fall back through to the entry
  // point. The engaged flag will be clear when checked a second time.
1:
  push {lr}              // 16-bit instruction
  bl generic_save_state  // 32-bit instruction
  b 1f                   // 16-bit instruction
.ifnc \opt_label1,'-'
regular_func \opt_label1
.endif
.ifnc \opt_label2,'-'
regular_func \opt_label2
.endif
  // This is the actual entry point:
\type\()_func \func
  PCMP apsr_nzcv
  bmi 1b
1:
.endm

.macro saving_func_return
  bx lr
.endm

double_section __rp2350_dcp_engaged_state_save_restore
.thumb_func
generic_save_state:
  sub sp, #24
  push {r0, r1}
  // do save here
  PXMD r0, r1
  strd r0, r1, [sp, #8 + 0]
  PYMD r0, r1
  strd r0, r1, [sp, #8 + 8]
  REFD r0, r1
  strd r0, r1, [sp, #8 + 16]
  pop {r0, r1}
  blx lr
  // <- wrapped function returns here
  // fall through into restore:
.thumb_func
generic_restore_state:
  // do restore here
  pop {r12, r14}
  WXMD r12, r14
  pop {r12, r14}
  WYMD r12, r14
  pop {r12, r14}
  WEFD r12, r14
  pop {pc}

// ============== ARITHMETIC FUNCTIONS ===============

double_wrapper_section __aeabi_dmul
saving_func wrapper __aeabi_dmul
push {r4,r14}
dcp_dmul_m r0,r1,r0,r1,r2,r3,r0,r1,r2,r3,r4,r12,r14
pop {r4,pc}

// ============== CONVERSION FUNCTIONS ===============

double_wrapper_section __aeabi_d2f
saving_func wrapper __aeabi_d2f double2float
@ with rounding
  dcp_double2float_m r0,r0,r1
  saving_func_return

double_wrapper_section __aeabi_i2d
saving_func wrapper __aeabi_i2d int2double
  dcp_int2double_m r0,r1,r0
  saving_func_return

double_wrapper_section __aeabi_ui2d
saving_func wrapper __aeabi_ui2d uint2double
  dcp_uint2double_m r0,r1,r0
  saving_func_return

double_section double2int
saving_func regular double2int
double2int_entry:
  lsls r2, r1, #1
  bcc double2int_z_entry // positive is ok for int64_z
  lsrs r3, r2, #21
  beq double2int_z_entry // 0 or -0 or denormal is ok for int_z

  adds r3, #1
  subs r3, r3, #0x400
  bcc 1f // <1 means subtract 1
  cmp r3, #31
  bge double2int_z_entry // must be an integer or maxed out
  lsls r2, r1, #12
  adds r2, r2, r0, lsr #20 // r3 now has highest 32 mantissa bits
  lsls r2, r3
  orrs r2, r2, r0, lsl #12 // these bits are all guaranteed to be in the fraction
  beq double2int_z_entry // integer
1:
  dcp_double2int_m r0,r0,r1
  subs r0, #1
saving_func_return

double_wrapper_section __aeabi_d2iz
saving_func wrapper __aeabi_d2iz double2int_z
double2int_z_entry:
@ with truncation towards 0
  dcp_double2int_m r0,r0,r1
  // note: this works with either saved or not saved call as it is just a `bx lr`
  saving_func_return

double_wrapper_section __aeabi_d2uiz
saving_func wrapper __aeabi_d2uiz double2uint double2uint_z
double2uint_z_entry:
@ with truncation towards 0
  dcp_double2uint_m r0,r0,r1
  saving_func_return

double_section double2int_r
saving_func regular double2int_r
@ with rounding
  dcp_double2int_r_m r0,r0,r1
  saving_func_return

double_section double2uint_r
saving_func regular double2uint_r
@ with rounding
  dcp_double2uint_r_m r0,r0,r1
  saving_func_return

@ ====================================================================
@ Excerpt of pico-sdk src/rp2_common/pico_float/float_aeabi_dcp.S
@ (Copyright (c) 2024 Raspberry Pi (Trading) Ltd., BSD-3-Clause); its
@ saving_func / generic save-restore copy is the one above.
@ ====================================================================

// ============== ARITHMETIC FUNCTIONS ===============

float_wrapper_section __aeabi_fadd
saving_func wrapper __aeabi_fadd
  dcp_fadd_m r0,r0,r1
  saving_func_return

float_wrapper_section __aeabi_fsub
saving_func wrapper __aeabi_fsub
  dcp_fsub_m r0,r0,r1
  saving_func_return

float_wrapper_section __aeabi_frsub
saving_func wrapper __aeabi_frsub
  dcp_fsub_m r0,r1,r0
  saving_func_return

float_wrapper_section __aeabi_fmul
saving_func wrapper __aeabi_fmul
  dcp_fmul_m r0,r0,r1,r0,r1
  saving_func_return

float_section fclassify
saving_func regular fclassify
  dcp_fclassify_m apsr_nzcv,r0
  saving_func_return

// ============== CONVERSION FUNCTIONS ===============

float_wrapper_section __aeabi_f2d
saving_func wrapper __aeabi_f2d float2double
  dcp_float2double_m r0,r1,r0
  saving_func_return

float_wrapper_section __aeabi_i2f
saving_func  wrapper __aeabi_i2f int2float
@ with rounding
  dcp_int2float_m r0,r0
  saving_func_return

float_wrapper_section __aeabi_ui2f
saving_func wrapper __aeabi_ui2f uint2float
@ with rounding
  dcp_uint2float_m r0,r0
  saving_func_return

float_wrapper_section __aeabi_f2iz
saving_func wrapper __aeabi_f2iz float2int_z
@ with truncation towards 0
float2int_z_entry:
  dcp_float2int_m r0,r0
  saving_func_return

float_wrapper_section __aeabi_f2uiz
saving_func wrapper __aeabi_f2uiz float2uint_z float2uint
@ with truncation towards 0
float2uint_z_entry:
  dcp_float2uint_m r0,r0
  saving_func_return

float_section float2int
// (not a real thing - kept because we use wrapper in saving_func)
saving_func regular float2int
float2int_entry:
  lsls r1, r0, #1
  // r0 = abs(zero)                   => r1 = 0x00000000
  // r0 = abs(denornaml)              => r1 = 0x00xxxxxx
  // r0 = abs(1.0f)                   => r1 = 0x7f000000
  // r0 = abs(inf/nan)                => r1 = 0xffxxxxxx
  bls float2int_z_entry // input positive or zero or -zero are ok for int64_z
  lsrs r1, #24
  beq float2int_z_entry // input denormal is flushed to zero anyway
  subs r1, #0x7f
  bcc 1f // input < 1.0f means we need to subtract 1 after conversion
  // mask off all but fractional bits
  lsls r2, r0, r1
  lsls r2, #9
  beq float2int_z_entry // input is integer
1:
  WXFC r0, r0
  ADD0
  ADD1
  NTDC
  RDIC r0
  subs r0, #1
saving_func_return

// ============== COMPARISON FUNCTIONS ===============

float_wrapper_section __aeabi_fcmp
saving_func wrapper __aeabi_cfrcmple
  dcp_fcmp_m apsr_nzcv,r1,r0 // with arguments reversed
  bvs cmp_nan
  saving_func_return

// these next two can be the same function in the absence of exceptions
saving_func wrapper __aeabi_cfcmple
  dcp_fcmp_m apsr_nzcv,r0,r1
  bvs cmp_nan
  saving_func_return

// It is not clear from the ABI documentation whether cfcmpeq must set the C flag
// in the same way as cfcmple. If not, we could save the "bvs" below; but we
// err on the side of caution.
saving_func wrapper __aeabi_cfcmpeq
  dcp_fcmp_m apsr_nzcv,r0,r1
  bvs cmp_nan
  saving_func_return

// If the result of a flag-setting comparison is "unordered" then we need to set C and clear Z.
// We could conceivably just do lsrs r12,r14,#1, or even cmp r14,r14,lsr#1 as (a) r14 here is a
// return address and r14b0=1 for Thumb mode; (b) we are unlikely to be returning to address 0.
cmp_nan:
  movs r12, #3 // r12 does not need to be preserved by the flag-setting comparisons
  lsrs r12, #1 // set C, clear Z
  saving_func_return

float_wrapper_section __aeabi_fcmplt
saving_func wrapper __aeabi_fcmplt
  dcp_fcmp_m apsr_nzcv,r1,r0
  ite hi
  movhi r0,#1
  movls r0,#0
  saving_func_return
