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
@      +0x1C how many of the 18 FP-area words are not the sentinel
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
@   S6 Secure CMSE caller frame across IRQ0 and a local FP call
@   +0x7C 0x600D600D when every scenario ran
@
@ Nested / tail-chained NVIC IRQs (IRQ0 = 0x80, IRQ1 = 0x40, IRQ2 = 0xC0),
@ results at REC2 (word offsets):
@
@   S7 thread -> IRQ0 (lazy, no FP) -> IRQ1 preempts (basic frame) and its
@      first FP insn saves the *thread* context into IRQ0's frame
@      +0x00 FPCCR in IRQ0            +0x04 FPCAR in IRQ0
@      +0x08 IRQ0 frame base          +0x0C FPCCR at IRQ1 entry
@      +0x10 FPCAR at IRQ1 entry      +0x14 IRQ1 EXC_RETURN
@      +0x18 IRQ1 frame base          +0x1C S0 IRQ1 read
@      +0x20 FPCCR after IRQ1's FP insn
@      +0x24 FPCCR in IRQ0 after IRQ1 returned
@      +0x28 thread FPSCR after the return
@      +0x100..+0x140 IRQ0's FP area (S0-S15, FPSCR) as IRQ1 saved it
@      +0x144..+0x180 thread S0-S15 after the return
@   S8 IRQ0 owns an FP context (S0-S15 = fp_h, FPSCR = FPSCR_H) and is
@      preempted by a lazy IRQ1 entry
@      (b) IRQ1 without FP:
@      +0x30 FPCCR at IRQ1 entry      +0x34 FPCAR at IRQ1 entry
@      +0x38 IRQ1 EXC_RETURN          +0x3C IRQ1 frame base
@      +0x40 FPCCR in IRQ0 after the return
@      +0x44 IRQ0 FPSCR after         +0x184..+0x1C0 IRQ0 S0-S15 after
@      (c) IRQ1 with FP (saves IRQ0's context into its own frame):
@      +0x48 S0 IRQ1 read             +0x4C IRQ1 EXC_RETURN
@      +0x50 FPCAR after IRQ1's save  +0x54 IRQ1 frame base
@      +0x1C4..+0x204 IRQ1's FP area (S0-S15, FPSCR) as saved
@      +0x208..+0x244 IRQ0 S0-S15 after   +0x58 IRQ0 FPSCR after
@      +0x248..+0x284 thread S0-S15 after S8  +0x5C thread FPSCR after
@   S9 thread -> IRQ0 (lazy, no FP) pends IRQ2 (lower priority) which
@      tail-chains and saves the thread context with its first FP insn
@      +0x60 FPCAR in IRQ0            +0x64 FPCCR at IRQ2 entry
@      +0x68 FPCAR at IRQ2 entry      +0x6C IRQ2 EXC_RETURN
@      +0x70 FPCCR after IRQ2's FP insn  +0x74 thread FPSCR after
@      +0x288..+0x2C4 thread S0-S15 after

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
.equ REC2,        0x2003E800
.equ MODE,        0x3F0             @ REC2 offset: which scenario runs
.equ NVIC_ISER0,  0xE000E100
.equ NVIC_ISPR0,  0xE000E200
.equ NVIC_IPR0,   0xE000E400
.equ FPSCR_H,     0x00C00000        @ RMode = RZ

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
    .word irq0_handler + 1          @ 16 IRQ0
    .word irq1_handler + 1          @ 17 IRQ1
    .word irq2_handler + 1          @ 18 IRQ2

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

    @ --- S7-S9: NVIC IRQs. IRQ0 = 0x80, IRQ1 = 0x40, IRQ2 = 0xC0.
    ldr     r0, =NVIC_IPR0
    ldr     r1, =0x00C04080
    str     r1, [r0]
    ldr     r0, =NVIC_ISER0
    mov     r1, #7
    str     r1, [r0]
    ldr     r6, =REC2

    @ --- S7: a preempting handler performs the thread's lazy save.
    bl      load_thread_fp
    mov     r1, #7
    str     r1, [r6, #MODE]
    bl      pend_irq0
    vmrs    r1, fpscr
    str     r1, [r6, #0x28]
    add     r0, r6, #0x144
    vstm    r0, {s0-s15}

    @ --- S8: a handler's own FP context under a nested lazy entry.
    bl      load_thread_fp
    mov     r1, #8
    str     r1, [r6, #MODE]
    bl      pend_irq0
    vmrs    r1, fpscr
    str     r1, [r6, #0x5C]
    add     r0, r6, #0x248
    vstm    r0, {s0-s15}

    @ --- S9: the lazy save is performed by a tail-chained handler.
    bl      load_thread_fp
    mov     r1, #9
    str     r1, [r6, #MODE]
    bl      pend_irq0
    vmrs    r1, fpscr
    str     r1, [r6, #0x74]
    add     r0, r6, #0x288
    vstm    r0, {s0-s15}

    bl      load_thread_fp
    mov     r1, #10
    str     r1, [r6, #MODE]
    sub     sp, #72
    vlstm   sp
    bl      pend_irq0
    mrs     r1, control
    str     r1, [r4, #0x6c]
    bl      fp_callee
    vlldm   sp
    add     sp, #72
    vmrs    r1, fpscr
    str     r1, [r4, #0x64]
    add     r0, r4, #0x240
    vstm    r0, {s0-s15}
    ldr     r1, =0x600D600D
    str     r1, [r4, #0x7C]
all_done:
    b       all_done

fp_callee:
    movs    r0, #0
    vmov    s0, r0
    vmov    s15, r0
    vmsr    fpscr, r0
    bx      lr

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
    ldr     r0, [r1]
    str     r0, [r4, #0x0C]
    @ Count the FP-area words (S0-S15, FPSCR, reserved) entry wrote.
    ldr     r2, =SENTINEL
    mov     r3, #18
    mov     r5, #0
1:  ldr     r0, [r1], #4
    cmp     r0, r2
    it      ne
    addne   r5, r5, #1
    subs    r3, r3, #1
    bne     1b
    str     r5, [r4, #0x1C]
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

@ Pend IRQ0 from Thread mode; it is taken before the next instruction.
pend_irq0:
    ldr     r0, =NVIC_ISPR0
    mov     r1, #1
    str     r1, [r0]
    dsb
    isb
    bx      lr

@ Pend IRQ`r1` (bit mask in r1) from a handler.
pend_irq:
    ldr     r0, =NVIC_ISPR0
    str     r1, [r0]
    dsb
    isb
    bx      lr

@ Copy 17 words (S0-S15, FPSCR of an FP area) from r0 to r1.
copy_fp_area:
    mov     r2, #17
1:  ldr     r3, [r0], #4
    str     r3, [r1], #4
    subs    r2, r2, #1
    bne     1b
    bx      lr

@ Overwrite the caller-saved FP state (S0-S15, FPSCR).
clobber_fp:
    ldr     r0, =fp_clobber
    vldm    r0, {s0-s15}
    mov     r1, #0
    vmsr    fpscr, r1
    bx      lr

irq0_handler:
    mov     r2, sp                  @ frame base
    push    {r4-r7, lr}
    mov     r7, r2
    ldr     r6, =REC2
    ldr     r0, [r6, #MODE]
    cmp     r0, #7
    beq     irq0_s7
    cmp     r0, #8
    beq     irq0_s8
    cmp     r0, #10
    bne     irq0_s9
    ldr     r1, =REC
    str     r0, [r1, #0x68]
    pop     {r4-r7, pc}

irq0_s7:
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r6, #0x00]
    ldr     r0, =FPCAR
    ldr     r1, [r0]
    str     r1, [r6, #0x04]
    str     r7, [r6, #0x08]
    mov     r1, #2                  @ IRQ1 preempts
    bl      pend_irq
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r6, #0x24]
    pop     {r4-r7, pc}

irq0_s8:
    vmov    r1, s0                  @ saves the thread context, opens ours
    ldr     r0, =fp_h
    vldm    r0, {s0-s15}
    ldr     r1, =FPSCR_H
    vmsr    fpscr, r1
    @ (b) IRQ1 without FP instructions.
    mov     r1, #0x81
    str     r1, [r6, #MODE]
    mov     r1, #2
    bl      pend_irq
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r6, #0x40]
    vmrs    r1, fpscr
    str     r1, [r6, #0x44]
    add     r0, r6, #0x184
    vstm    r0, {s0-s15}
    @ (c) IRQ1 with FP instructions.
    mov     r1, #0x82
    str     r1, [r6, #MODE]
    mov     r1, #2
    bl      pend_irq
    vmrs    r1, fpscr
    str     r1, [r6, #0x58]
    add     r0, r6, #0x208
    vstm    r0, {s0-s15}
    pop     {r4-r7, pc}

irq0_s9:
    ldr     r0, =FPCAR
    ldr     r1, [r0]
    str     r1, [r6, #0x60]
    mov     r1, #4                  @ IRQ2: lower priority, tail-chains
    bl      pend_irq
    pop     {r4-r7, pc}

irq1_handler:
    mov     r2, sp                  @ frame base
    mov     r3, lr                  @ EXC_RETURN
    push    {r4-r7, lr}
    mov     r7, r2
    mov     r5, r3
    ldr     r6, =REC2
    ldr     r0, [r6, #MODE]
    cmp     r0, #7
    beq     irq1_s7
    cmp     r0, #0x81
    beq     irq1_s8b
    b       irq1_s8c

irq1_s7:
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r6, #0x0C]
    ldr     r0, =FPCAR
    ldr     r1, [r0]
    str     r1, [r6, #0x10]
    str     r5, [r6, #0x14]
    str     r7, [r6, #0x18]
    vmov    r1, s0                  @ saves the thread context at FPCAR
    str     r1, [r6, #0x1C]
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r6, #0x20]
    ldr     r0, [r6, #0x04]         @ IRQ0's FPCAR
    add     r1, r6, #0x100
    bl      copy_fp_area
    bl      clobber_fp
    pop     {r4-r7, pc}

irq1_s8b:
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r6, #0x30]
    ldr     r0, =FPCAR
    ldr     r1, [r0]
    str     r1, [r6, #0x34]
    str     r5, [r6, #0x38]
    str     r7, [r6, #0x3C]
    pop     {r4-r7, pc}

irq1_s8c:
    vmov    r1, s0                  @ saves IRQ0's context in our frame
    str     r1, [r6, #0x48]
    str     r5, [r6, #0x4C]
    ldr     r0, =FPCAR
    ldr     r1, [r0]
    str     r1, [r6, #0x50]
    str     r7, [r6, #0x54]
    add     r0, r7, #0x20
    add     r1, r6, #0x1C4
    bl      copy_fp_area
    bl      clobber_fp
    pop     {r4-r7, pc}

irq2_handler:
    mov     r3, lr                  @ EXC_RETURN
    push    {r4-r7, lr}
    ldr     r6, =REC2
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r6, #0x64]
    ldr     r0, =FPCAR
    ldr     r1, [r0]
    str     r1, [r6, #0x68]
    str     r3, [r6, #0x6C]
    vmov    r1, s0                  @ saves the thread context at FPCAR
    ldr     r0, =FPCCR
    ldr     r1, [r0]
    str     r1, [r6, #0x70]
    bl      clobber_fp
    pop     {r4-r7, pc}

default_handler:
    b       default_handler

.ltorg

.align 2
fp_init:
    .word 0x40000000, 0x40000001, 0x40000002, 0x40000003
    .word 0x40000004, 0x40000005, 0x40000006, 0x40000007
    .word 0x40000008, 0x40000009, 0x4000000A, 0x4000000B
    .word 0x4000000C, 0x4000000D, 0x4000000E, 0x4000000F
fp_h:
    .word 0x50000000, 0x50000001, 0x50000002, 0x50000003
    .word 0x50000004, 0x50000005, 0x50000006, 0x50000007
    .word 0x50000008, 0x50000009, 0x5000000A, 0x5000000B
    .word 0x5000000C, 0x5000000D, 0x5000000E, 0x5000000F
fp_clobber:
    .word 0xDEAD0000, 0xDEAD0001, 0xDEAD0002, 0xDEAD0003
    .word 0xDEAD0004, 0xDEAD0005, 0xDEAD0006, 0xDEAD0007
    .word 0xDEAD0008, 0xDEAD0009, 0xDEAD000A, 0xDEAD000B
    .word 0xDEAD000C, 0xDEAD000D, 0xDEAD000E, 0xDEAD000F
