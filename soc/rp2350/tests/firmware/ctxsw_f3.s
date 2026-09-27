@ Fault step F3 E2E firmware: a minimal preemptive two-task kernel on the
@ RP2350 Cortex-M33 using SVC (start / yield), SysTick (time slice) and
@ PendSV (context switch), the classic RTOS arrangement.
@
@   * reset (Thread, MSP) configures SHPR3 (SysTick 0x80, PendSV 0xF0 =
@     lowest), builds task B's initial PSP frame and issues `svc #0`.
@   * SVCall #0 builds task A's frame, starts SysTick (RVR = 499, processor
@     clock) and returns to Thread/PSP with EXC_RETURN 0xFFFFFFFD.
@   * SysTick pends PendSV; task B also yields with `svc #1` (SVCall pends
@     PendSV) every 50 loop iterations.
@   * PendSV saves r4-r11 on the outgoing task's PSP stack, swaps TCB[cur]
@     and restores the other task. After SWITCH_LIMIT switches it stops
@     SysTick, so the run settles.
@
@ Each task keeps a marker in callee-saved r6 and checks it every
@ iteration; a corrupted context stores 0xBAD at CORRUPT.
@
@ TCB (words): +0 current task, +4 PSP of task A, +8 PSP of task B,
@ +12 switch count, +16 yield count, +20 SysTick entries.

.syntax unified
.cpu cortex-m33
.thumb

.equ TCB,          0x2003E000
.equ CNT_A,        0x2003E020
.equ CNT_B,        0x2003E024
.equ CORRUPT,      0x2003E028
.equ STACK_A_TOP,  0x20030000
.equ STACK_B_TOP,  0x20031000
.equ SWITCH_LIMIT, 8
.equ SCB_ICSR,     0xE000ED04
.equ SCB_VTOR,     0xE000ED08
.equ SCB_SHPR3,    0xE000ED20
.equ SYST_CSR,     0xE000E010
.equ SYST_RVR,     0xE000E014
.equ SYST_CVR,     0xE000E018
.equ PENDSVSET,    0x10000000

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
    .word pendsv_handler + 1        @ 14 PendSV
    .word systick_handler + 1       @ 15 SysTick

.section .text
.global reset_handler
reset_handler:
    ldr     r0, =SCB_VTOR
    ldr     r1, =vectors
    str     r1, [r0]
    ldr     r0, =SCB_SHPR3
    ldr     r1, =0x80F00000         @ SysTick 0x80, PendSV 0xF0
    str     r1, [r0]
    @ Task B: 8 software-saved words (r4-r11 = 0) below an 8-word
    @ hardware frame returning to task_b.
    ldr     r0, =STACK_B_TOP - 64
    ldr     r1, =task_b
    str     r1, [r0, #32 + 24]
    ldr     r1, =0x01000000         @ xPSR.T
    str     r1, [r0, #32 + 28]
    ldr     r2, =TCB
    str     r0, [r2, #8]
    svc     #0
reset_unreachable:
    b       reset_unreachable

svc_handler:
    tst     lr, #4
    ite     eq
    mrseq   r0, msp
    mrsne   r0, psp
    ldr     r1, [r0, #24]           @ stacked PC (after the SVC)
    ldrb    r1, [r1, #-2]           @ SVC imm8
    cmp     r1, #0
    beq     svc_start
    @ svc #1: yield
    ldr     r2, =TCB
    ldr     r3, [r2, #16]
    adds    r3, #1
    str     r3, [r2, #16]
    ldr     r2, =SCB_ICSR
    ldr     r3, =PENDSVSET
    str     r3, [r2]
    bx      lr

svc_start:
    ldr     r0, =STACK_A_TOP - 32
    ldr     r1, =task_a
    str     r1, [r0, #24]
    ldr     r1, =0x01000000
    str     r1, [r0, #28]
    msr     psp, r0
    ldr     r2, =TCB
    movs    r3, #0
    str     r3, [r2]                @ current = A
    ldr     r0, =SYST_RVR
    ldr     r1, =499
    str     r1, [r0]
    ldr     r0, =SYST_CVR
    str     r3, [r0]
    ldr     r0, =SYST_CSR
    movs    r1, #7                  @ ENABLE | TICKINT | CLKSOURCE
    str     r1, [r0]
    ldr     lr, =0xFFFFFFFD         @ Thread, PSP, basic frame
    bx      lr

systick_handler:
    ldr     r2, =TCB
    ldr     r3, [r2, #20]
    adds    r3, #1
    str     r3, [r2, #20]
    ldr     r2, =SCB_ICSR
    ldr     r3, =PENDSVSET
    str     r3, [r2]
    bx      lr

.global pendsv_handler
pendsv_handler:
    mrs     r0, psp
    stmdb   r0!, {r4-r11}
    ldr     r2, =TCB
    ldr     r1, [r2]                @ current
    add     r3, r2, #4
    str     r0, [r3, r1, lsl #2]
    eor     r1, r1, #1
    str     r1, [r2]
    ldr     r0, [r3, r1, lsl #2]
    ldmia   r0!, {r4-r11}
    msr     psp, r0
    ldr     r3, [r2, #12]
    adds    r3, #1
    str     r3, [r2, #12]
    cmp     r3, #SWITCH_LIMIT
    blo     pendsv_ret
    ldr     r1, =SYST_CSR
    movs    r0, #0
    str     r0, [r1]                @ stop the time slice
pendsv_ret:
    bx      lr

.global task_a
task_a:
    ldr     r4, =CNT_A
    ldr     r6, =0xAAAA0006
task_a_loop:
    ldr     r0, [r4]
    adds    r0, #1
    str     r0, [r4]
    ldr     r1, =0xAAAA0006
    cmp     r6, r1
    bne     corrupt
    b       task_a_loop

.global task_b
task_b:
    ldr     r4, =CNT_B
    ldr     r6, =0xBBBB0006
    movs    r7, #0
task_b_loop:
    ldr     r0, [r4]
    adds    r0, #1
    str     r0, [r4]
    ldr     r1, =0xBBBB0006
    cmp     r6, r1
    bne     corrupt
    adds    r7, #1
    cmp     r7, #50
    bne     task_b_loop
    movs    r7, #0
    svc     #1                      @ yield
    b       task_b_loop

corrupt:
    ldr     r0, =CORRUPT
    ldr     r1, =0xBAD
    str     r1, [r0]
corrupt_loop:
    b       corrupt_loop

default_handler:
    b       default_handler

.ltorg
