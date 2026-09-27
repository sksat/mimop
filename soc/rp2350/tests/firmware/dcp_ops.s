@ RP2350 double-precision coprocessor (DCP, CP4) exercise — Phase R-4 coproc
@ Step 3 (DCP step A).
@
@ Runs the pico-sdk DCP double routines over a table of operand pairs:
@ the canned macros of `hardware_dcp/dcp_canned.inc.S` (vendored verbatim in
@ pico_sdk_dcp/, BSD-3-Clause, pico-sdk 2.3) and the __aeabi_dadd / dsub /
@ drsub / dcmp* / cdcmp* / dclassify wrappers of
@ `pico_double/double_aeabi_dcp.S`, whose relevant part (state save/restore,
@ `saving_func`, arithmetic and comparison wrappers) is reproduced below
@ with only the section / function-label helpers of `pico/asm_helper.S`
@ replaced by local macros:
@
@   Copyright (c) 2024 Raspberry Pi (Trading) Ltd.
@   SPDX-License-Identifier: BSD-3-Clause
@
@ LDRD/STRD and POP.W are written as LDR/STR sequences with the same effect
@ throughout (the RP2350 decoder does not implement them yet; marked
@ `essiun:` inside the SDK excerpt).
@
@ It also pre-empts in-flight canned sequences with calls to the saving
@ wrappers (the SDK's engaged-flag protocol, as an interrupt handler would).
@
@ I/O (written / read by tests/dcp_e2e.rs):
@   IN_BASE:  word 0 = pair count N; pairs at IN_BASE + 16 + 16*i (a, b as
@             little-endian doubles)
@   OUT_BASE: 32-word record per pair (layout in tests/dcp_e2e.rs)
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

@ a - b with a call to `inner` after instruction k of dcp_dsub_m.
.macro interrupted_dsub k, out
    WXUP r4,r5
    .if \k == 1
    bl   inner
    .endif
    WYUP r6,r7
    .if \k == 2
    bl   inner
    .endif
    ADD0
    .if \k == 3
    bl   inner
    .endif
    SUB1
    .if \k == 4
    bl   inner
    .endif
    NRDD
    .if \k == 5
    bl   inner
    .endif
    RDDS r0,r1
    str r0, [r9, #\out]
    str r1, [r9, #\out + 4]
.endm

@ r0 = fn(a, b) stored at OUT + off.
.macro int_cmp fn, off
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   \fn
    str  r0, [r9, #\off]
.endm

.equ IN_BASE,  0x20008000
.equ OUT_BASE, 0x20018000
.equ DONE,     0x600D600D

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
    add  r8, r8, #16                @ -> first pair
    ldr  r9, =OUT_BASE
1:
    cmp  r10, #0
    beq  9f
    ldr r4, [r8, #0]
    ldr r5, [r8, #0 + 4]           @ a
    ldr r6, [r8, #8]
    ldr r7, [r8, #8 + 4]           @ b

    @ [0..5] arithmetic wrappers
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __aeabi_dadd
    str r0, [r9, #0]
    str r1, [r9, #0 + 4]
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __aeabi_dsub
    str r0, [r9, #8]
    str r1, [r9, #8 + 4]
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __aeabi_drsub
    str r0, [r9, #16]
    str r1, [r9, #16 + 4]
    @ [6..7] inline canned macro, operands straight from r4..r7
    dcp_dadd_m r0,r1, r4,r5,r6,r7
    str r0, [r9, #24]
    str r1, [r9, #24 + 4]

    @ [8..13] integer comparison wrappers
    int_cmp __aeabi_dcmpeq, 32
    int_cmp __aeabi_dcmplt, 36
    int_cmp __aeabi_dcmple, 40
    int_cmp __aeabi_dcmpge, 44
    int_cmp __aeabi_dcmpgt, 48
    int_cmp __aeabi_dcmpun, 52

    @ [14], [15], [17] flag-returning comparisons (APSR after the call)
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __aeabi_cdcmple
    mrs  r0, apsr
    str  r0, [r9, #56]
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __aeabi_cdrcmple
    mrs  r0, apsr
    str  r0, [r9, #60]
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __aeabi_cdcmpeq
    mrs  r0, apsr
    str  r0, [r9, #68]
    @ [16] dclassify(a) → flags in APSR
    mov r0, r4
    mov r1, r5
    bl   dclassify
    mrs  r0, apsr
    str  r0, [r9, #64]

    @ [18..27] a - b pre-empted after k = 1..5 instructions by a saving
    @ wrapper call computing b + a; [28..29] that inner result (k = 3).
    interrupted_dsub 1, 72
    interrupted_dsub 2, 80
    interrupted_dsub 3, 88
    interrupted_dsub 4, 96
    interrupted_dsub 5, 104
    @ [30] APSR after PCMP apsr_nzcv once everything finished (N = engaged)
    PCMP apsr_nzcv
    mrs  r0, apsr
    str  r0, [r9, #120]
    @ [31] dcmp(a, b) pre-empted after ADD0: raw RCMP word
    WXUP r4,r5
    WYUP r6,r7
    ADD0
    bl   inner
    RCMP r0
    str  r0, [r9, #124]

    add  r8, r8, #16
    add  r9, r9, #128
    sub  r10, r10, #1
    b    1b
9:
    ldr  r11, =DONE
    b    .

@ The "interrupt handler": b + a through the saving wrapper (clobbers the
@ DCP registers unless the wrapper saves them). Keeps r4..r11.
.thumb_func
inner:
    push {r4, lr}
    mov  r0, r6
    mov  r1, r7
    mov  r2, r4
    mov  r3, r5
    bl   __aeabi_dadd
    str r0, [r9, #112]
    str r1, [r9, #112 + 4]
    pop  {r4, pc}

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
  @ essiun: each `strd r0, r1, [sp, #8 + n]` of the SDK is written as two
  @ `str` (same memory effect) — the RP2350 decoder has no LDRD/STRD yet.
  sub sp, #24
  push {r0, r1}
  // do save here
  PXMD r0, r1
  str r0, [sp, #8 + 0]
  str r1, [sp, #8 + 0 + 4]
  PYMD r0, r1
  str r0, [sp, #8 + 8]
  str r1, [sp, #8 + 8 + 4]
  REFD r0, r1
  str r0, [sp, #8 + 16]
  str r1, [sp, #8 + 16 + 4]
  pop {r0, r1}
  blx lr
  // <- wrapped function returns here
  // fall through into restore:
.thumb_func
generic_restore_state:
  // do restore here
  @ essiun: each SDK `pop {r12, r14}` (POP.W) is written as two
  @ post-indexed LDR.W (same effect) — the RP2350 decoder has no 32-bit
  @ LDM/POP yet.
  ldr r12, [sp], #4
  ldr r14, [sp], #4
  WXMD r12, r14
  ldr r12, [sp], #4
  ldr r14, [sp], #4
  WYMD r12, r14
  ldr r12, [sp], #4
  ldr r14, [sp], #4
  WEFD r12, r14
  pop {pc}

// ============== ARITHMETIC FUNCTIONS ===============

double_wrapper_section __aeabi_dadd
saving_func wrapper __aeabi_dadd
  dcp_dadd_m r0,r1,r0,r1,r2,r3
  saving_func_return

double_wrapper_section __aeabi_dsub
saving_func wrapper __aeabi_dsub
  dcp_dsub_m r0,r1,r0,r1,r2,r3
  saving_func_return

double_wrapper_section __aeabi_drsub
saving_func wrapper __aeabi_drsub
  dcp_dsub_m r0,r1,r2,r3,r0,r1
  saving_func_return

double_section dclassify
saving_func regular dclassify
  @ (#if defined(__ARM_PCS_VFP) vmov r0,r1,d0 #endif — soft-float here)
  dcp_dclassify_m apsr_nzcv,r0,r1
  saving_func_return

// ============== COMPARISON FUNCTIONS ===============

double_wrapper_section __aeabi_dcmpun
saving_func wrapper __aeabi_dcmpun
  dcp_dcmp_m r0,r0,r1,r2,r3
  // extract unordered bit
  ubfx r0, r0, #28, #1
  saving_func_return

double_wrapper_section __aeabi_dcmp
saving_func wrapper __aeabi_cdrcmple
  dcp_dcmp_m apsr_nzcv,r2,r3,r0,r1 // with arguments reversed
  bvs cmp_nan
  saving_func_return

// these next two can be the same function in the absence of exceptions
saving_func wrapper __aeabi_cdcmple
//wrapper_func __aeabi_dcmp
  dcp_dcmp_m apsr_nzcv,r0,r1,r2,r3
  bvs cmp_nan
  saving_func_return

// It is not clear from the ABI documentation whether cdcmpeq must set the C flag
// in the same way as cdcmple. If not, we could save the "bvs" below; but we
// err on the side of caution.
saving_func wrapper __aeabi_cdcmpeq
//wrapper_func __aeabi_dcmp
  dcp_dcmp_m apsr_nzcv,r0,r1,r2,r3
  bvs cmp_nan
  saving_func_return

// If the result of a flag-setting comparison is "unordered" then we need to set C and clear Z.
// We could conceivably just do lsrs r12,r14,#1, or even cmp r14,r14,lsr#1 as (a) r14 here is a
// return address and r14b0=1 for Thumb mode; (b) we are unlikely to be returning to address 0.
cmp_nan:
  movs r12, #3 // r12 does not need to be preserved by the flag-setting comparisons
  lsrs r12, #1 // set C, clear Z
  saving_func_return

// int FUNC_NAME(__aeabi_dcmpeq)(double, double)         result (1, 0) denotes (=, ?<>) [2], use for C == and !=
double_wrapper_section __aeabi_dcmpeq
saving_func wrapper __aeabi_dcmpeq
  dcp_dcmp_m r0,r0,r1,r2,r3
  // extract Z
  ubfx r0, r0, #30, #1
  saving_func_return

// int FUNC_NAME(__aeabi_dcmplt)(double, double)         result (1, 0) denotes (<, ?>=) [2], use for C <
double_wrapper_section __aeabi_dcmplt
saving_func wrapper __aeabi_dcmplt
  dcp_dcmp_m apsr_nzcv,r2,r3,r0,r1
  ite hi
  movhi r0,#1
  movls r0,#0
  saving_func_return

// int FUNC_NAME(__aeabi_dcmple)(double, double)         result (1, 0) denotes (<=, ?>) [2], use for C <=
double_wrapper_section __aeabi_dcmple
saving_func wrapper __aeabi_dcmple
  dcp_dcmp_m apsr_nzcv,r2,r3,r0,r1
  ite hs
  movhs r0,#1
  movlo r0,#0
  saving_func_return

// int FUNC_NAME(__aeabi_dcmpge)(double, double)         result (1, 0) denotes (>=, ?<) [2], use for C >=
double_wrapper_section __aeabi_dcmpge
saving_func wrapper __aeabi_dcmpge
  dcp_dcmp_m apsr_nzcv,r0,r1,r2,r3
  ite hs
  movhs r0,#1
  movlo r0,#0
  saving_func_return

// int FUNC_NAME(__aeabi_dcmpgt)(double, double)         result (1, 0) denotes (>, ?<=) [2], use for C >
double_wrapper_section __aeabi_dcmpgt
saving_func wrapper __aeabi_dcmpgt
  dcp_dcmp_m apsr_nzcv,r0,r1,r2,r3
  ite hi
  movhi r0,#1
  movls r0,#0
  saving_func_return
