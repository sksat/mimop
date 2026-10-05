@ Lazy FP context preservation E2E firmware (RP2350 Cortex-M33, ARMv8-M
@ FPCCR.LSPEN / LSPACT / FPCAR, PreserveFPState, VLSTM / VLLDM).
@
@ Thread mode owns an FP context: S0-S15 = fp_init (0x40000000 + n),
@ FPSCR = N | RP. Exceptions taken from it reserve the extended frame;
@ with LSPEN = 1 the FP area is only written when the handler executes
@ its first FP instruction. Results go to REC (word offsets):
@
@   S1 lazy entry, handler without FP instructions
@      +0x00 FPCCR in the handler     +0x04 FPCAR in the handler
@      +0x08 handler SP (frame)       +0x0C word at FPCAR (still sentinel)
@      +0x10 EXC_RETURN               +0x14 FPCCR after the return
@      +0x18 thread FPSCR after the return
@      +0x100..+0x13C thread S0-S15 after the return
@   S2 lazy entry, the handler's first FP instruction saves the context
@      +0x20 FPCCR before the FP insn +0x24 S0 the handler read
@      +0x28 FPCCR after the FP insn  +0x2C thread FPSCR after the return
@      +0x30 thread CONTROL after the return
@      +0x140..+0x180 the frame's FP area (S0-S15, FPSCR) as saved
@      +0x184..+0x1C0 thread S0-S15 after the return (handler clobbered)
@   S3 LSPEN = 0: eager stacking
@      +0x34 stacked S0 read before any FP insn  +0x38 FPCCR in the handler
@   S4 the lazy save faults (FPCAR moved onto unmapped memory), BusFault
@      at the SVCall priority: pended, LSPACT cleared, the FP insn runs
@      +0x40 FPCCR after the FP insn  +0x44 CFSR after the FP insn
@      +0x48 CFSR seen by the BusFault handler (taken after the SVC)
@      +0x4C BusFault count after the SVC returned
@   S5 the same with SVCall at priority 8: the BusFault preempts, the FP
@      insn is abandoned and retried once the handler restored FPCAR
@      +0x50 S0 the SVC handler read  +0x54 FPCCR after the FP insn
@      +0x58 BusFault count           +0x5C CFSR seen by the BusFault handler
@      +0x1C4..+0x200 thread S0-S15 after the return
@   S6 VLSTM / VLLDM (no Security Extension: UNDEFINED)
@      +0x60 CFSR for VLSTM           +0x64 CFSR for VLLDM
@      +0x68 UsageFault count
@   +0x7C 0x600D600D when every scenario ran

.syntax unified
.cpu cortex-m33
.fpu fpv5-sp-d16
.thumb

.equ REC,         0x2003E000
.equ SAVED_FPCAR, 0x2003E400
.equ BF_COUNT,    0x2003E404
.equ UF_COUNT,    0x2003E408
.equ BF_CFSR,     0x2003E40C
.equ SCB_VTOR,    0xE000ED08
.equ SCB_SHPR2,   0xE000ED1C
.equ SCB_SHCSR,   0xE000ED24
.equ SCB_CFSR,    0xE000ED28
.equ SCB_CPACR,   0xE000ED88
.equ FPCCR,       0xE000EF34
.equ FPCAR,       0xE000EF38
.equ FPSCR_THR,   0x80400000        @ N | RMode = RP
.equ SENTINEL,    0x5EED5EED
.equ UNMAPPED,    0x30000000

.section .vectors, "ax"
.align 2
vectors:
    .word 0x20040000                @ 0  initial SP
    .word reset_handler + 1         @ 1  reset
    .word default_handler + 1       @ 2  NMI
    .word default_handler + 1       @ 3  HardFault
    .word default_handler + 1       @ 4  MemManage
    .word bus_handler + 1           @ 5  BusFault
    .word usage_handler + 1         @ 6  UsageFault
    .word 0, 0, 0, 0                @ 7-10 reserved
    .word svc_handler + 1           @ 11 SVCall
    .word default_handler + 1       @ 12 DebugMonitor
    .word 0                         @ 13 reserved
    .word default_handler + 1       @ 14 PendSV
    .word default_handler + 1       @ 15 SysTick

.section .text
.global reset_handler
reset_handler:
    ldr     r0, =SCB_VTOR
    ldr     r1, =vectors
    str     r1, [r0]
    ldr     r4, =REC

    @ CP10/CP11 full access; BusFault and UsageFault enabled.
    ldr     r0, =SCB_CPACR
    ldr     r1, [r0]
    orr     r1, r1, #0x00F00000
    str     r1, [r0]
    ldr     r0, =SCB_SHCSR
    mov     r1, #0x00060000         @ BUSFAULTENA | USGFAULTENA
    str     r1, [r0]
    dsb
    isb

    bl      load_thread_fp

    @ --- S1: lazy entry, the handler never touches the FPU.
    @ Fill the FP area the SVC frame will reserve (SP - 0x48 .. SP - 4).
    mov     r0, sp
    sub     r0, r0, #0x48
    ldr     r1, =SENTINEL
    mov     r2, #18
1:  str     r1, [r0], #4
    subs    r2, r2, #1
    bne     1b
    svc     #1
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r4, #0x14]
    vmrs    r1, fpscr
    str     r1, [r4, #0x18]
    add     r0, r4, #0x100
    vstm    r0, {s0-s15}

    @ --- S2: the handler's first FP instruction saves the context.
    svc     #2
    vmrs    r1, fpscr
    str     r1, [r4, #0x2C]
    mrs     r1, control
    str     r1, [r4, #0x30]
    add     r0, r4, #0x184
    vstm    r0, {s0-s15}

    @ --- S3: LSPEN = 0 (eager).
    ldr     r5, =FPCCR
    mov     r1, #0x80000000         @ ASPEN only
    str     r1, [r5]
    svc     #3
    mov     r1, #0xC0000000         @ ASPEN | LSPEN
    str     r1, [r5]

    @ --- S4: lazy save fault that cannot preempt the SVC (both priority 0).
    svc     #4
    ldr     r0, =BF_CFSR
    ldr     r1, [r0]
    str     r1, [r4, #0x48]
    ldr     r0, =BF_COUNT
    ldr     r1, [r0]
    str     r1, [r4, #0x4C]

    @ --- S5: lazy save fault that preempts (SVCall at priority 8).
    bl      load_thread_fp          @ S4 left the thread S0-S15 UNKNOWN
    ldr     r0, =SCB_SHPR2
    mov     r1, #0x80000000
    str     r1, [r0]
    svc     #5
    add     r0, r4, #0x1C4
    vstm    r0, {s0-s15}

    @ --- S6: VLSTM / VLLDM are UNDEFINED without the Security Extension.
    .inst.w 0xec2d0a00              @ vlstm sp
    ldr     r0, =SCB_CFSR
    ldr     r1, [r0]
    str     r1, [r4, #0x60]
    str     r1, [r0]                @ W1C
    .inst.w 0xec3d0a00              @ vlldm sp
    ldr     r1, [r0]
    str     r1, [r4, #0x64]
    str     r1, [r0]
    ldr     r0, =UF_COUNT
    ldr     r1, [r0]
    str     r1, [r4, #0x68]

    ldr     r1, =0x600D600D
    str     r1, [r4, #0x7C]
all_done:
    b       all_done

@ Thread FP context: S0-S15 = fp_init, FPSCR = N | RP (FPCA = 1).
load_thread_fp:
    ldr     r0, =fp_init
    vldm    r0, {s0-s15}
    ldr     r1, =FPSCR_THR
    vmsr    fpscr, r1
    bx      lr

svc_handler:
    push    {r5, lr}
    ldr     r4, =REC
    ldr     r1, [sp, #8 + 24]       @ stacked PC (after the SVC)
    ldrb    r1, [r1, #-2]           @ SVC imm8
    cmp     r1, #1
    beq     svc_s1
    cmp     r1, #2
    beq     svc_s2
    cmp     r1, #3
    beq     svc_s3
    cmp     r1, #4
    beq     svc_s4
    b       svc_s5

svc_s1:
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r4, #0x00]
    ldr     r0, =FPCAR
    ldr     r1, [r0]
    str     r1, [r4, #0x04]
    add     r2, sp, #8
    str     r2, [r4, #0x08]
    ldr     r1, [r1]
    str     r1, [r4, #0x0C]
    ldr     r1, [sp, #4]            @ EXC_RETURN
    str     r1, [r4, #0x10]
    pop     {r5, pc}

svc_s2:
    ldr     r5, =FPCCR
    ldr     r1, [r5]
    str     r1, [r4, #0x20]
    vmov    r1, s0                  @ first FP insn: PreserveFPState
    str     r1, [r4, #0x24]
    ldr     r1, [r5]
    str     r1, [r4, #0x28]
    @ Copy the frame's FP area (S0-S15 at SP+0x20, FPSCR at SP+0x60).
    add     r0, sp, #8 + 0x20
    add     r1, r4, #0x140
    mov     r2, #17
1:  ldr     r3, [r0], #4
    str     r3, [r1], #4
    subs    r2, r2, #1
    bne     1b
    @ Clobber the whole caller-saved FP state.
    ldr     r0, =fp_clobber
    vldm    r0, {s0-s15}
    mov     r1, #0
    vmsr    fpscr, r1
    pop     {r5, pc}

svc_s3:
    ldr     r1, [sp, #8 + 0x20]     @ stacked S0, before any FP insn
    str     r1, [r4, #0x34]
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r4, #0x38]
    pop     {r5, pc}

svc_s4:
    ldr     r0, =FPCAR
    ldr     r1, =UNMAPPED
    str     r1, [r0]
    vmov    r1, s0                  @ save faults: BusFault pended, runs on
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r4, #0x40]
    ldr     r0, =SCB_CFSR
    ldr     r1, [r0]
    str     r1, [r4, #0x44]
    pop     {r5, pc}

svc_s5:
    ldr     r0, =FPCAR
    ldr     r1, [r0]
    ldr     r2, =SAVED_FPCAR
    str     r1, [r2]                @ the BusFault handler restores it
    ldr     r1, =UNMAPPED
    str     r1, [r0]
    vmov    r1, s0                  @ BusFault preempts; retried afterwards
    str     r1, [r4, #0x50]
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r4, #0x54]
    ldr     r0, =BF_COUNT
    ldr     r1, [r0]
    str     r1, [r4, #0x58]
    ldr     r0, =BF_CFSR
    ldr     r1, [r0]
    str     r1, [r4, #0x5C]
    pop     {r5, pc}

bus_handler:
    ldr     r0, =SCB_CFSR
    ldr     r1, [r0]
    str     r1, [r0]                @ W1C
    ldr     r2, =BF_CFSR
    str     r1, [r2]
    ldr     r0, =BF_COUNT
    ldr     r1, [r0]
    add     r1, r1, #1
    str     r1, [r0]
    @ S5: put FPCAR back so the retried save succeeds.
    ldr     r0, =SAVED_FPCAR
    ldr     r1, [r0]
    cbz     r1, 1f
    ldr     r2, =FPCAR
    str     r1, [r2]
1:  bx      lr

usage_handler:
    ldr     r0, =UF_COUNT
    ldr     r1, [r0]
    add     r1, r1, #1
    str     r1, [r0]
    ldr     r1, [sp, #24]           @ skip the UNDEFINED 32-bit insn
    add     r1, r1, #4
    str     r1, [sp, #24]
    bx      lr

default_handler:
    b       default_handler

.ltorg

.align 2
fp_init:
    .word 0x40000000, 0x40000001, 0x40000002, 0x40000003
    .word 0x40000004, 0x40000005, 0x40000006, 0x40000007
    .word 0x40000008, 0x40000009, 0x4000000A, 0x4000000B
    .word 0x4000000C, 0x4000000D, 0x4000000E, 0x4000000F
fp_clobber:
    .word 0xDEAD0000, 0xDEAD0001, 0xDEAD0002, 0xDEAD0003
    .word 0xDEAD0004, 0xDEAD0005, 0xDEAD0006, 0xDEAD0007
    .word 0xDEAD0008, 0xDEAD0009, 0xDEAD000A, 0xDEAD000B
    .word 0xDEAD000C, 0xDEAD000D, 0xDEAD000E, 0xDEAD000F
