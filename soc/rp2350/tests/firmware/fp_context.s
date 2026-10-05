@ FP context E2E firmware: FPCCR.ASPEN / FPDSCR / CONTROL.FPCA on the
@ RP2350 Cortex-M33 (ARMv8-M ExecuteFPCheck). Stacking runs with the reset
@ FPCCR.LSPEN = 1, so the S1 handler's first FP instruction is what writes
@ the thread FPSCR into the extended frame it reads back (lazy save; see
@ fp_lazy.s for the lazy mechanics themselves).
@
@ Thread mode runs with FPSCR = N | RN; FPDSCR = AHP | DN | FZ | RP. The
@ probe operation is 1.0 + 2^-30, which is 1.0 under RN and 0x3F800001
@ under RP, so the rounding mode the handler actually used is visible in
@ the result as well as in FPSCR. Results go to REC (word offsets):
@
@   R  register reset values / masks through the CPU bus
@      +0x00 FPCCR at reset            +0x04 FPDSCR at reset
@      +0x08 FPCCR after writing ~0 (lazy state R/W, Security fields RAZ)
@      +0x0C FPDSCR after writing ~0
@      +0x10 FPCAR after writing ~0
@   S1 ASPEN = 1: an SVC handler's first FP instruction opens a new FP
@      context
@      +0x14 thread FPSCR before the SVC      +0x18 CONTROL on entry
@      +0x1C handler 1.0 + 2^-30 (RP: 0x3F800001)
@      +0x20 CONTROL after the FP instruction (FPCA = 1)
@      +0x24 handler FPSCR (FPDSCR | IXC)     +0x28 EXC_RETURN (extended)
@      +0x2C stacked FPSCR in the extended frame (thread's)
@      +0x30 thread FPSCR after the return    +0x34 thread CONTROL
@   S2 ASPEN = 0: the handler inherits the thread FPSCR, FPCA stays 0
@      +0x38 handler 1.0 + 2^-30 (RN: 0x3F800000)
@      +0x3C CONTROL after the FP instruction (FPCA = 0)
@      +0x40 handler FPSCR (the thread's)     +0x44 EXC_RETURN (extended)
@   S3 ASPEN = 0 in Thread with FPCA = 0: FP use does not set FPCA, so
@      the next exception stacks a basic frame
@      +0x48 thread CONTROL after the FP instruction
@      +0x4C EXC_RETURN (basic)
@   +0x60 0x600D600D when every scenario ran

.syntax unified
.cpu cortex-m33
.fpu fpv5-sp-d16
.thumb

.equ REC,         0x2003E000
.equ SCB_VTOR,    0xE000ED08
.equ SCB_CPACR,   0xE000ED88
.equ FPCCR,       0xE000EF34
.equ FPCAR,       0xE000EF38
.equ FPDSCR,      0xE000EF3C
.equ FPDSCR_VAL,  0x07400000        @ AHP | DN | FZ | RMode = RP
.equ FPSCR_THR,   0x80000000        @ N | RMode = RN
.equ ONE,         0x3F800000
.equ TINY,        0x30800000        @ 2^-30

.section .vectors, "ax"
.align 2
vectors:
    .word 0x20040000                @ 0  initial SP
    .word reset_handler + 1         @ 1  reset
    .word default_handler + 1       @ 2  NMI
    .word default_handler + 1       @ 3  HardFault
    .word default_handler + 1       @ 4  MemManage
    .word default_handler + 1       @ 5  BusFault
    .word default_handler + 1       @ 6  UsageFault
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

    @ --- R: reset values and implemented-bit masks
    ldr     r5, =FPCCR
    ldr     r6, =FPDSCR
    ldr     r1, [r5]
    str     r1, [r4, #0x00]
    ldr     r1, [r6]
    str     r1, [r4, #0x04]
    mov     r1, #0xFFFFFFFF
    str     r1, [r5]
    str     r1, [r6]
    ldr     r2, =FPCAR
    str     r1, [r2]
    ldr     r1, [r5]
    str     r1, [r4, #0x08]
    ldr     r1, [r6]
    str     r1, [r4, #0x0C]
    ldr     r1, [r2]
    str     r1, [r4, #0x10]
    ldr     r1, =0xC0000000         @ ASPEN | LSPEN (reset)
    str     r1, [r5]
    ldr     r1, =FPDSCR_VAL
    str     r1, [r6]

    @ Enable CP10/CP11 (full access).
    ldr     r0, =SCB_CPACR
    ldr     r1, [r0]
    orr     r1, r1, #0x00F00000
    str     r1, [r0]
    dsb
    isb

    @ --- S1: ASPEN = 1
    ldr     r1, =ONE
    vmov    s1, r1                  @ first FP insn: FPCA = 1, FPSCR = FPDSCR
    ldr     r1, =TINY
    vmov    s2, r1
    ldr     r1, =FPSCR_THR
    vmsr    fpscr, r1               @ thread context: N | RN
    vadd.f32 s0, s1, s2             @ RN: 1.0, IXC
    vmrs    r1, fpscr
    str     r1, [r4, #0x14]
s1_svc:
    svc     #1
    vmrs    r1, fpscr
    str     r1, [r4, #0x30]
    mrs     r1, control
    str     r1, [r4, #0x34]

    @ --- S2: ASPEN = 0 (Thread FPCA is still 1)
    ldr     r1, =0x40000000         @ LSPEN only
    str     r1, [r5]
s2_svc:
    svc     #2

    @ --- S3: ASPEN = 0, Thread FPCA cleared by MSR CONTROL
    mrs     r1, control
    bic     r1, r1, #4
    msr     control, r1
    isb
    vadd.f32 s0, s1, s2
    mrs     r1, control
    str     r1, [r4, #0x48]
s3_svc:
    svc     #3

    ldr     r1, =0x600D600D
    str     r1, [r4, #0x60]
all_done:
    b       all_done

svc_handler:
    ldr     r4, =REC
    ldr     r1, [sp, #24]           @ stacked PC (after the SVC)
    ldrb    r1, [r1, #-2]           @ SVC imm8
    cmp     r1, #2
    beq     svc_s2
    bhi     svc_s3

    @ S1: new FP context from FPDSCR
    mrs     r1, control
    str     r1, [r4, #0x18]
    vadd.f32 s3, s1, s2             @ ExecuteFPCheck: FPCA = 1, FPSCR = FPDSCR
    vmov    r1, s3
    str     r1, [r4, #0x1C]
    mrs     r1, control
    str     r1, [r4, #0x20]
    vmrs    r1, fpscr
    str     r1, [r4, #0x24]
    str     lr, [r4, #0x28]
    ldr     r1, [sp, #0x60]         @ extended frame: FPSCR after S0-S15
    str     r1, [r4, #0x2C]
    bx      lr

svc_s2:
    vadd.f32 s3, s1, s2             @ ASPEN = 0: inherits the thread FPSCR
    vmov    r1, s3
    str     r1, [r4, #0x38]
    mrs     r1, control
    str     r1, [r4, #0x3C]
    vmrs    r1, fpscr
    str     r1, [r4, #0x40]
    str     lr, [r4, #0x44]
    bx      lr

svc_s3:
    str     lr, [r4, #0x4C]
    bx      lr

default_handler:
    b       default_handler

.ltorg
