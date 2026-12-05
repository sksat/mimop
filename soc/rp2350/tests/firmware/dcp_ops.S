@ RP2350 double-precision coprocessor (DCP, CP4) exercise, step A.
@
@ Runs pico-sdk DCP code over a table of operand pairs: the canned macros
@ of hardware/dcp_canned.inc.S and the __aeabi_dadd / dsub / drsub /
@ dcmp* / cdcmp* / dclassify wrappers of pico_double/double_aeabi_dcp.S,
@ both taken from the pinned third_party/pico-sdk and assembled by
@ essiun_testkit::firmware::build_pico_sdk_dcp. The wrappers are called by
@ their __wrap_ names (WRAPPER_FUNC_NAME), which an SDK build reaches
@ through the linker's --wrap option.
@
@ interrupted_dsub expands dcp_dsub_m with a call to a saving wrapper after
@ instruction k, standing in for an interrupt handler that pre-empts an
@ engaged DCP, so the SDK's engaged-flag save/restore runs mid-sequence.
@
@ I/O (written / read by tests/dcp_e2e.rs):
@   IN_BASE:  word 0 = pair count N; pairs at IN_BASE + 16 + 16*i (a, b as
@             little-endian doubles)
@   OUT_BASE: 32-word record per pair (layout in tests/dcp_e2e.rs)
@   r11 = 0x600D600D when finished.

.syntax unified
.cpu cortex-m33
.thumb

#include "hardware/dcp_instr.inc.S"
#include "hardware/dcp_canned.inc.S"

@ a - b with a call to `inner` after instruction k of dcp_dsub_m.
.macro interrupted_dsub k, out
    @ sdk-expansion dcp_dsub_m r0,r1,r4,r5,r6,r7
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
    @ sdk-expansion-end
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
    bl   __wrap___aeabi_dadd
    str r0, [r9, #0]
    str r1, [r9, #0 + 4]
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __wrap___aeabi_dsub
    str r0, [r9, #8]
    str r1, [r9, #8 + 4]
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __wrap___aeabi_drsub
    str r0, [r9, #16]
    str r1, [r9, #16 + 4]
    @ [6..7] inline canned macro, operands straight from r4..r7
    dcp_dadd_m r0,r1, r4,r5,r6,r7
    str r0, [r9, #24]
    str r1, [r9, #24 + 4]

    @ [8..13] integer comparison wrappers
    int_cmp __wrap___aeabi_dcmpeq, 32
    int_cmp __wrap___aeabi_dcmplt, 36
    int_cmp __wrap___aeabi_dcmple, 40
    int_cmp __wrap___aeabi_dcmpge, 44
    int_cmp __wrap___aeabi_dcmpgt, 48
    int_cmp __wrap___aeabi_dcmpun, 52

    @ [14], [15], [17] flag-returning comparisons (APSR after the call)
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __wrap___aeabi_cdcmple
    mrs  r0, apsr
    str  r0, [r9, #56]
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __wrap___aeabi_cdrcmple
    mrs  r0, apsr
    str  r0, [r9, #60]
    mov r0, r4
    mov r1, r5
    mov r2, r6
    mov r3, r7
    bl   __wrap___aeabi_cdcmpeq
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
    @ [30] APSR after PCMP r15 once everything finished (N = engaged)
    PCMP r15
    mrs  r0, apsr
    str  r0, [r9, #120]
    @ [31] dcmp(a, b) pre-empted after ADD0: raw RCMP word
    @ sdk-expansion dcp_dcmp_m r0,r4,r5,r6,r7
    WXUP r4,r5
    WYUP r6,r7
    ADD0
    bl   inner
    RCMP r0
    @ sdk-expansion-end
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
    bl   __wrap___aeabi_dadd
    str r0, [r9, #112]
    str r1, [r9, #112 + 4]
    pop  {r4, pc}

.ltorg

