@ Fault step F1 E2E firmware: synchronous fault delivery on the RP2350
@ Cortex-M33 (UsageFault / HardFault / SVCall, escalation, lockup).
@
@ The vector table installs HardFault / UsageFault / SVCall / IRQ0
@ handlers. The three fault handlers share `fault_common`, which appends a
@ 12-word record per exception at REC_PTR:
@
@   +0  tag (3 = HardFault, 6 = UsageFault, 11 = SVCall)
@   +4  stacked PC      +8  stacked LR      +12 stacked xPSR
@   +16 EXC_RETURN      +20 CFSR            +24 HFSR
@   +28 SHCSR           +32 IPSR            +36 ICSR
@   +40 frame address (MSP/PSP at handler entry)
@
@ then W1C-clears CFSR/HFSR and, when a CFSR cause was recorded (a real
@ fault, not an SVC), advances the stacked PC past the faulting 16/32-bit
@ instruction so execution continues after it. Thread code writes
@ checkpoints at CHK. The Rust test (`tests/fault_e2e.rs`) resolves the
@ scenario labels (s1_udf, ...) from the ELF symbol table.
@
@ Handler labels are plain (non-.thumb_func) so `label + 1` is the Thumb
@ vector; `ldr rX, =label` of a plain code label yields an even address,
@ which the INVSTATE scenarios rely on.

.syntax unified
.cpu cortex-m33
.fpu fpv5-sp-d16
.thumb

.equ REC_PTR,     0x2003E000
.equ HF_AGAIN,    0x2003E004
.equ REC_BASE,    0x2003E100
.equ CHK,         0x2003F000
.equ SCB_ICSR,    0xE000ED04
.equ SCB_VTOR,    0xE000ED08
.equ SCB_SHPR2,   0xE000ED1C
.equ SCB_SHCSR,   0xE000ED24
.equ SCB_CFSR,    0xE000ED28
.equ NVIC_ISER0,  0xE000E100
.equ NVIC_ISPR0,  0xE000E200
.equ NVIC_IPR0,   0xE000E400
.equ USGFAULTENA, 0x40000

.section .vectors, "ax"
.align 2
vectors:
    .word 0x20040000                @ 0  initial SP
    .word reset_handler + 1         @ 1  reset
    .word default_handler + 1       @ 2  NMI
    .word hardfault_handler + 1     @ 3  HardFault
    .word default_handler + 1       @ 4  MemManage
    .word default_handler + 1       @ 5  BusFault
    .word usagefault_handler + 1    @ 6  UsageFault
    .word 0, 0, 0, 0                @ 7-10 reserved
    .word svc_handler + 1           @ 11 SVCall
    .word default_handler + 1       @ 12 DebugMonitor
    .word 0                         @ 13 reserved
    .word default_handler + 1       @ 14 PendSV
    .word default_handler + 1       @ 15 SysTick
    .word irq0_handler + 1          @ 16 IRQ0

.section .text
.global reset_handler
reset_handler:
    ldr     r0, =SCB_VTOR
    ldr     r1, =vectors
    str     r1, [r0]
    ldr     r0, =REC_PTR
    ldr     r1, =REC_BASE
    str     r1, [r0]

    @ --- S1: UsageFault enabled, 16-bit UDF -> UsageFault UNDEFINSTR
    ldr     r0, =SCB_SHCSR
    mov     r1, #USGFAULTENA
    str     r1, [r0]
s1_udf:
    udf     #0

    @ --- S2: UsageFault disabled, 32-bit UDF.W -> HardFault FORCED
    ldr     r0, =SCB_SHCSR
    movs    r1, #0
    str     r1, [r0]
s2_udf:
    udf.w   #1
    ldr     r0, =SCB_SHCSR
    mov     r1, #USGFAULTENA
    str     r1, [r0]

    @ --- S3: BX to an even address -> INVSTATE (stacked PC = the BX)
    ldr     r0, =s3_target
s3_bx:
    bx      r0
s3_target:

    @ --- S4: BLX to an even address -> INVSTATE, LR not written
    ldr     r0, =s4_after
    ldr     r1, =0x5A5A5A5B
    mov     lr, r1
s4_blx:
    blx     r0
s4_after:
    ldr     r2, =CHK
    str     lr, [r2, #0]

    @ --- S5: POP {r4, pc} with an even PC -> INVSTATE, nothing popped
    movs    r4, #0x11
    ldr     r0, =0x20000100
    movs    r1, #0x22
    push    {r0}
    push    {r1}
    mov     r5, sp
s5_pop:
    pop     {r4, pc}
    ldr     r2, =CHK
    str     r4, [r2, #4]
    mov     r1, sp
    subs    r1, r1, r5
    str     r1, [r2, #8]
    add     sp, #8

    @ --- S6: VADD with CPACR = 0 -> UsageFault NOCP
s6_vadd:
    vadd.f32 s0, s0, s0

    @ --- S7: SVC from Thread mode, SVCall priority 0x80
    ldr     r0, =SCB_SHPR2
    mov     r1, #0x80000000
    str     r1, [r0]
s7_svc:
    svc     #5

    @ --- S8: PRIMASK = 1 blocks UsageFault (priority 0) -> HardFault FORCED
    cpsid   i
s8_udf:
    udf     #2
    cpsie   i

    @ --- S9: SVC from Handler mode (IRQ0 at priority 0x40)
    ldr     r0, =NVIC_IPR0
    movs    r1, #0x40
    str     r1, [r0]
    ldr     r0, =NVIC_ISER0
    movs    r1, #1
    str     r1, [r0]
    ldr     r0, =NVIC_ISPR0
    str     r1, [r0]
    nop
    nop

    @ --- all delivery scenarios done
    ldr     r0, =CHK
    ldr     r1, =0x600D600D
    str     r1, [r0, #12]

    @ --- S10: the HardFault handler itself faults -> lockup
    ldr     r0, =HF_AGAIN
    movs    r1, #1
    str     r1, [r0]
    ldr     r0, =SCB_SHCSR
    movs    r1, #0
    str     r1, [r0]
s10_udf:
    udf     #3
    b       .

irq0_handler:
    @ SVCall (0x80) cannot preempt IRQ0 (0x40): escalates to HardFault.
s9_svc1:
    svc     #7
    @ Raise SVCall above IRQ0: now the SVC nests.
    ldr     r0, =SCB_SHPR2
    mov     r1, #0x20000000
    str     r1, [r0]
s9_svc2:
    svc     #8
    bx      lr

hardfault_handler:
    ldr     r0, =HF_AGAIN
    ldr     r0, [r0]
    cmp     r0, #0
    bne     hf_again_udf
    movs    r3, #3
    b       fault_common
hf_again_udf:
    udf     #9

usagefault_handler:
    movs    r3, #6
    b       fault_common

svc_handler:
    movs    r3, #11
    b       fault_common

default_handler:
    b       default_handler

fault_common:
    tst     lr, #4
    ite     eq
    mrseq   r0, msp
    mrsne   r0, psp
    ldr     r1, =REC_PTR
    ldr     r2, [r1]
    str     r3, [r2, #0]
    ldr     r12, [r0, #24]
    str     r12, [r2, #4]
    ldr     r12, [r0, #20]
    str     r12, [r2, #8]
    ldr     r12, [r0, #28]
    str     r12, [r2, #12]
    str     lr, [r2, #16]
    ldr     r1, =SCB_CFSR
    ldr     r3, [r1]
    str     r3, [r2, #20]
    ldr     r12, [r1, #4]
    str     r12, [r2, #24]
    ldr     r12, [r1, #-4]
    str     r12, [r2, #28]
    mrs     r12, ipsr
    str     r12, [r2, #32]
    ldr     r1, =SCB_ICSR
    ldr     r12, [r1]
    str     r12, [r2, #36]
    str     r0, [r2, #40]
    adds    r2, #48
    ldr     r1, =REC_PTR
    str     r2, [r1]
    @ W1C the fault status registers.
    ldr     r1, =SCB_CFSR
    mov     r12, #0xFFFFFFFF
    str     r12, [r1]
    str     r12, [r1, #4]
    @ Skip the faulting instruction only for a real fault (CFSR != 0).
    cbz     r3, 1f
    ldr     r12, [r0, #24]
    ldrh    r1, [r12]
    lsrs    r1, r1, #11
    cmp     r1, #0x1D
    ite     hs
    addhs   r12, r12, #4
    addlo   r12, r12, #2
    str     r12, [r0, #24]
1:
    bx      lr
