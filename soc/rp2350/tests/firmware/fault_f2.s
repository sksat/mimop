@ Fault step F2 E2E firmware: precise BusFault / UNALIGNED / DIVBYZERO /
@ STKOF and stacking / unstacking faults on the RP2350 Cortex-M33.
@
@ HardFault / BusFault / UsageFault / SVCall share `fault_common`, which
@ appends a 12-word record per exception at REC_PTR:
@
@   +0  tag (3 HardFault, 5 BusFault, 6 UsageFault, 11 SVCall)
@   +4  stacked PC      +8  stacked LR      +12 stacked xPSR
@   +16 EXC_RETURN      +20 CFSR            +24 HFSR
@   +28 SHCSR           +32 BFAR            +36 IPSR
@   +40 frame address (MSP/PSP at handler entry)
@   +44 ACTION
@
@ then W1C-clears CFSR/HFSR and continues according to ACTION:
@
@   0  skip the faulting 16/32-bit instruction (when CFSR != 0) and return
@   2  return to the stacked LR (the stacked PC itself is not fetchable)
@   1  "recover": the frame is not usable (stacking / unstacking fault), so
@      it is not read at all. Clear MSPLIM / PSPLIM, rebuild a Thread frame
@      below SAVED_SP returning to RESUME, reset ACTION to 0 and return
@      through it.
@
@ Thread code writes checkpoints at CHK. The Rust test
@ (`tests/fault_f2_e2e.rs`) resolves the scenario labels from the ELF
@ symbol table.

.syntax unified
.cpu cortex-m33
.thumb

.equ REC_PTR,     0x2003E000
.equ ACTION,      0x2003E004
.equ SAVED_SP,    0x2003E008
.equ RESUME,      0x2003E00C
.equ REC_BASE,    0x2003E100
.equ CHK,         0x2003F000
.equ SRAM_END,    0x20082000
.equ SCB_VTOR,    0xE000ED08
.equ SCB_CCR,     0xE000ED14
.equ SCB_SHCSR,   0xE000ED24
.equ SCB_CFSR,    0xE000ED28
.equ NVIC_ISER0,  0xE000E100
.equ NVIC_ISPR0,  0xE000E200
.equ FAULTS_ENA,  0x60000          @ USGFAULTENA | BUSFAULTENA
.equ USGFAULTENA, 0x40000

.section .vectors, "ax"
.align 2
vectors:
    .word 0x20040000                @ 0  initial SP
    .word reset_handler + 1         @ 1  reset
    .word default_handler + 1       @ 2  NMI
    .word hardfault_handler + 1     @ 3  HardFault
    .word default_handler + 1       @ 4  MemManage
    .word busfault_handler + 1      @ 5  BusFault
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
    ldr     r0, =SCB_SHCSR
    ldr     r1, =FAULTS_ENA
    str     r1, [r0]

    @ --- S1: LDR from 0x30000000 (no bus slave) -> BusFault PRECISERR
    ldr     r0, =0x30000000
s1_ldr:
    ldr     r1, [r0]

    @ --- S2: BusFault disabled, STR to 0x60000004 -> HardFault FORCED
    ldr     r0, =SCB_SHCSR
    ldr     r1, =USGFAULTENA
    str     r1, [r0]
    ldr     r0, =0x60000000
s2_str:
    str     r1, [r0, #4]
    ldr     r0, =SCB_SHCSR
    ldr     r1, =FAULTS_ENA
    str     r1, [r0]

    @ --- S3: STMIA whose third word is past the end of SRAM: nothing is
    @     stored, r0 is not written back
    ldr     r0, =SRAM_END - 8
    ldr     r1, =0x5E5E0001
    str     r1, [r0]
    ldr     r1, =0x5E5E0002
    str     r1, [r0, #4]
    movs    r1, #0x11
    movs    r2, #0x22
    movs    r3, #0x33
s3_stm:
    stmia   r0!, {r1, r2, r3}
    ldr     r4, =CHK
    str     r0, [r4, #0]
    ldr     r1, =SRAM_END - 8
    ldr     r2, [r1]
    str     r2, [r4, #4]
    ldr     r2, [r1, #4]
    str     r2, [r4, #8]

    @ --- S4: BLX to 0x30000001 -> instruction fetch BusFault IBUSERR
    ldr     r0, =ACTION
    movs    r1, #2
    str     r1, [r0]
    ldr     r0, =0x30000001
s4_blx:
    blx     r0
s4_after:
    ldr     r0, =ACTION
    movs    r1, #0
    str     r1, [r0]

    @ --- S5: LDRD from a non-word-aligned address -> UNALIGNED
    ldr     r0, =0x20001002
s5_ldrd:
    ldrd    r2, r3, [r0]

    @ --- S6: unaligned LDR works with UNALIGN_TRP = 0, traps with 1
    ldr     r0, =0x20001000
    ldr     r1, =0x44332211
    str     r1, [r0]
    ldr     r1, =0x88776655
    str     r1, [r0, #4]
    adds    r0, #1
    ldr     r1, [r0]
    ldr     r4, =CHK
    str     r1, [r4, #12]
    ldr     r2, =SCB_CCR
    ldr     r3, [r2]
    orr     r3, r3, #8
    str     r3, [r2]
s6_ldr:
    ldr     r1, [r0]
    ldr     r2, =SCB_CCR
    ldr     r3, [r2]
    bic     r3, r3, #8
    str     r3, [r2]

    @ --- S7: UDIV by zero gives 0; with DIV_0_TRP, SDIV by 0 -> DIVBYZERO
    movs    r0, #100
    movs    r1, #0
    movs    r2, #0x77
    udiv    r2, r0, r1
    ldr     r4, =CHK
    str     r2, [r4, #16]
    ldr     r2, =SCB_CCR
    ldr     r3, [r2]
    orr     r3, r3, #16
    str     r3, [r2]
    movs    r2, #0x77
s7_sdiv:
    sdiv    r2, r0, r1
    ldr     r4, =CHK
    str     r2, [r4, #20]
    ldr     r2, =SCB_CCR
    ldr     r3, [r2]
    bic     r3, r3, #16
    str     r3, [r2]

    @ --- S8: MSPLIM = SP - 32; PUSH of 36 bytes -> STKOF, SP unchanged.
    @     (The UsageFault frame itself fits exactly at the limit.)
    mov     r5, sp
    sub     r0, r5, #32
    msr     msplim, r0
s8_push:
    push    {r0-r7, lr}
    mov     r0, sp
    subs    r0, r5, r0
    ldr     r4, =CHK
    str     r0, [r4, #24]
    movs    r0, #0
    msr     msplim, r0

    @ --- S9: SVC with MSP just above the end of SRAM: the frame cannot be
    @     stacked -> derived BusFault STKERR (outranks SVCall), SVCall left
    @     pending and taken after the BusFault handler recovers.
    ldr     r0, =SRAM_END - 16
    ldr     r1, =0x5E5E0009
    str     r1, [r0]
    mov     r0, sp
    ldr     r1, =SAVED_SP
    str     r0, [r1]
    ldr     r0, =s9_resume + 1
    ldr     r1, =RESUME
    str     r0, [r1]
    ldr     r0, =ACTION
    movs    r1, #1
    str     r1, [r0]
    ldr     r0, =SRAM_END + 16
    mov     sp, r0
s9_svc:
    svc     #1
s9_resume:
    ldr     r0, =SRAM_END - 16
    ldr     r1, [r0]
    ldr     r4, =CHK
    str     r1, [r4, #28]

    @ --- S10: IRQ0 handler moves MSP onto unmapped space before returning
    @     -> UNSTKERR, tail-chained into BusFault
    mov     r0, sp
    ldr     r1, =SAVED_SP
    str     r0, [r1]
    ldr     r0, =s10_resume + 1
    ldr     r1, =RESUME
    str     r0, [r1]
    ldr     r0, =ACTION
    movs    r1, #1
    str     r1, [r0]
    ldr     r0, =NVIC_ISER0
    movs    r1, #1
    str     r1, [r0]
    ldr     r0, =NVIC_ISPR0
    str     r1, [r0]
    nop
    nop
s10_resume:

    @ --- S11: MSPLIM = SP - 16: the SVCall frame (32 bytes) violates it
    @     -> derived UsageFault STKOF with MSP = MSPLIM, SVCall pending.
    mov     r0, sp
    ldr     r1, =SAVED_SP
    str     r0, [r1]
    ldr     r0, =s11_resume + 1
    ldr     r1, =RESUME
    str     r0, [r1]
    ldr     r0, =ACTION
    movs    r1, #1
    str     r1, [r0]
    mov     r0, sp
    subs    r0, #16
    msr     msplim, r0
s11_svc:
    svc     #2
s11_resume:

    ldr     r0, =CHK
    ldr     r1, =0x600D600D
    str     r1, [r0, #32]
.global all_done
.thumb_func
all_done:
    b       all_done

irq0_handler:
    ldr     r0, =0x30000000
    msr     msp, r0
    bx      lr

hardfault_handler:
    movs    r3, #3
    b       fault_common

busfault_handler:
    movs    r3, #5
    b       fault_common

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
    str     lr, [r2, #16]
    ldr     r1, =SCB_CFSR
    ldr     r3, [r1]
    str     r3, [r2, #20]
    ldr     r12, [r1, #4]
    str     r12, [r2, #24]
    ldr     r12, [r1, #-4]
    str     r12, [r2, #28]
    ldr     r12, [r1, #16]
    str     r12, [r2, #32]
    mrs     r12, ipsr
    str     r12, [r2, #36]
    str     r0, [r2, #40]
    ldr     r1, =ACTION
    ldr     r1, [r1]
    str     r1, [r2, #44]
    cmp     r1, #1
    beq     2f
    ldr     r12, [r0, #24]
    str     r12, [r2, #4]
    ldr     r12, [r0, #20]
    str     r12, [r2, #8]
    ldr     r12, [r0, #28]
    str     r12, [r2, #12]
2:
    adds    r2, #48
    ldr     r1, =REC_PTR
    str     r2, [r1]
    @ W1C the fault status registers.
    ldr     r1, =SCB_CFSR
    mov     r12, #0xFFFFFFFF
    str     r12, [r1]
    str     r12, [r1, #4]
    ldr     r1, =ACTION
    ldr     r1, [r1]
    cmp     r1, #1
    beq     recover
    cmp     r1, #2
    beq     return_to_lr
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

return_to_lr:
    ldr     r12, [r0, #20]
    bic     r12, r12, #1
    str     r12, [r0, #24]
    bx      lr

recover:
    movs    r1, #0
    msr     msplim, r1
    msr     psplim, r1
    ldr     r2, =ACTION
    str     r1, [r2]
    ldr     r0, =SAVED_SP
    ldr     r0, [r0]
    subs    r0, #32
    ldr     r1, =RESUME
    ldr     r1, [r1]
    bic     r1, r1, #1
    str     r1, [r0, #24]
    ldr     r1, =0x01000000
    str     r1, [r0, #28]
    msr     msp, r0
    ldr     lr, =0xFFFFFFF9
    bx      lr
