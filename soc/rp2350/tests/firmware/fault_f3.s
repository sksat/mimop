@ Fault step F3 E2E firmware: SysTick, NMI, AIRCR.PRIGROUP and MemManage
@ IACCVIOL on the RP2350 Cortex-M33.
@
@ Results are written to REC (word offsets below); the Rust test
@ (`tests/fault_f3_e2e.rs`) resolves the scenario labels from the ELF
@ symbol table.
@
@   S1 SysTick periodic count (processor clock, RVR = 999, TICKINT)
@      +0x00 SysTick handler entry count     +0x04 IPSR in the handler
@      +0x08 SHCSR in the handler (SYSTICKACT)
@   S2 NMI (ICSR.PENDNMISET) taken with PRIMASK and FAULTMASK set
@      +0x10 IPSR   +0x14 PRIMASK   +0x18 FAULTMASK   +0x1C stacked PC
@      +0x20 FAULTMASK in Thread after the NMI return
@      +0x24 ICSR in the NMI handler
@   S3 PRIGROUP: IRQ0 (priority 0x60) pends IRQ1 (priority 0x40)
@      LOG0 / LOG1: entry/exit markers for PRIGROUP 0 / PRIGROUP 5
@   S4 IACCVIOL: BLX into the peripheral region
@      +0x40 CFSR  +0x44 stacked PC  +0x48 IPSR  +0x4C MMFAR (MemManage)
@      +0x50 CFSR  +0x54 HFSR  +0x58 stacked PC (HardFault escalation)
@   +0x60 0x600D600D when every scenario ran

.syntax unified
.cpu cortex-m33
.thumb

.equ REC,         0x2003E000
.equ LOGPTR,      0x2003E0FC
.equ LOG0,        0x2003E100
.equ LOG1,        0x2003E120
.equ SCB_ICSR,    0xE000ED04
.equ SCB_VTOR,    0xE000ED08
.equ SCB_AIRCR,   0xE000ED0C
.equ SCB_SHPR3,   0xE000ED20
.equ SCB_SHCSR,   0xE000ED24
.equ SCB_CFSR,    0xE000ED28
.equ SCB_HFSR,    0xE000ED2C
.equ SCB_MMFAR,   0xE000ED34
.equ SYST_CSR,    0xE000E010
.equ SYST_RVR,    0xE000E014
.equ SYST_CVR,    0xE000E018
.equ NVIC_ISER0,  0xE000E100
.equ NVIC_ICER0,  0xE000E180
.equ NVIC_ISPR0,  0xE000E200
.equ NVIC_IPR0,   0xE000E400
.equ MEMFAULTENA, 0x10000

.section .vectors, "ax"
.align 2
vectors:
    .word 0x20040000                @ 0  initial SP
    .word reset_handler + 1         @ 1  reset
    .word nmi_handler + 1           @ 2  NMI
    .word hardfault_handler + 1     @ 3  HardFault
    .word memmanage_handler + 1     @ 4  MemManage
    .word default_handler + 1       @ 5  BusFault
    .word default_handler + 1       @ 6  UsageFault
    .word 0, 0, 0, 0                @ 7-10 reserved
    .word default_handler + 1       @ 11 SVCall
    .word default_handler + 1       @ 12 DebugMonitor
    .word 0                         @ 13 reserved
    .word default_handler + 1       @ 14 PendSV
    .word systick_handler + 1       @ 15 SysTick
    .word irq0_handler + 1          @ 16 IRQ0
    .word irq1_handler + 1          @ 17 IRQ1

.section .text
.global reset_handler
reset_handler:
    ldr     r0, =SCB_VTOR
    ldr     r1, =vectors
    str     r1, [r0]
    ldr     r4, =REC

    @ --- S1: SysTick every 1000 processor clocks, count 5 entries
    ldr     r0, =SCB_SHPR3
    ldr     r1, =0x40000000         @ SysTick priority 0x40
    str     r1, [r0]
    ldr     r0, =SYST_RVR
    ldr     r1, =999
    str     r1, [r0]
    ldr     r0, =SYST_CVR
    movs    r1, #0
    str     r1, [r0]
    ldr     r0, =SYST_CSR
    movs    r1, #7                  @ ENABLE | TICKINT | CLKSOURCE
s1_enable:
    str     r1, [r0]
s1_wait:
    wfi
    ldr     r1, [r4, #0x00]
    cmp     r1, #5
    blo     s1_wait
    ldr     r0, =SYST_CSR
    movs    r1, #0
s1_stop:
    str     r1, [r0]

    @ --- S2: NMI with PRIMASK and FAULTMASK set
    cpsid   i
    cpsid   f
    ldr     r0, =SCB_ICSR
    mov.w   r1, #0x80000000         @ PENDNMISET
s2_pend:
    str     r1, [r0]
s2_after:
    mrs     r1, faultmask
    str     r1, [r4, #0x20]
    cpsie   f
    cpsie   i

    @ --- S3: PRIGROUP. IRQ0 = 0x60, IRQ1 = 0x40; IRQ0's handler pends IRQ1.
    ldr     r0, =NVIC_IPR0
    ldr     r1, =0x00004060
    str     r1, [r0]
    ldr     r0, =NVIC_ISER0
    movs    r1, #3
    str     r1, [r0]
    @ PRIGROUP 0: 0x40 < 0x60 preempts.
    ldr     r0, =LOGPTR
    ldr     r1, =LOG0
    str     r1, [r0]
    ldr     r0, =NVIC_ISPR0
    movs    r1, #1
    str     r1, [r0]
    @ PRIGROUP 5: group bits [7:6] -> 0x60 and 0x40 are both group 0x40,
    @ so IRQ1 waits for IRQ0 to return.
    ldr     r0, =SCB_AIRCR
    ldr     r1, =0x05FA0500
    str     r1, [r0]
    ldr     r0, =LOGPTR
    ldr     r1, =LOG1
    str     r1, [r0]
    ldr     r0, =NVIC_ISPR0
    movs    r1, #1
    str     r1, [r0]
    ldr     r0, =SCB_AIRCR
    ldr     r1, =0x05FA0000
    str     r1, [r0]
    ldr     r0, =NVIC_ICER0
    movs    r1, #3
    str     r1, [r0]

    @ --- S4: IACCVIOL. MemManage enabled: BLX to 0x40000000.
    ldr     r0, =SCB_SHCSR
    ldr     r1, =MEMFAULTENA
    str     r1, [r0]
    ldr     r0, =0x40000001
s4_blx:
    blx     r0
s4_ret:
    @ MemManage disabled: BLX to the PPB escalates to HardFault.
    ldr     r0, =SCB_SHCSR
    movs    r1, #0
    str     r1, [r0]
    ldr     r0, =0xE0000001
s4b_blx:
    blx     r0
s4b_ret:

    ldr     r1, =0x600D600D
    str     r1, [r4, #0x60]
.global all_done
.thumb_func
all_done:
    b       all_done

@ ---------------------------------------------------------------------------

systick_handler:
    ldr     r0, =REC
    ldr     r1, [r0, #0x00]
    adds    r1, #1
    str     r1, [r0, #0x00]
    mrs     r1, ipsr
    str     r1, [r0, #0x04]
    ldr     r2, =SCB_SHCSR
    ldr     r1, [r2]
    str     r1, [r0, #0x08]
    bx      lr

nmi_handler:
    ldr     r0, =REC
    mrs     r1, ipsr
    str     r1, [r0, #0x10]
    mrs     r1, primask
    str     r1, [r0, #0x14]
    mrs     r1, faultmask
    str     r1, [r0, #0x18]
    ldr     r1, [sp, #24]
    str     r1, [r0, #0x1C]
    ldr     r2, =SCB_ICSR
    ldr     r1, [r2]
    str     r1, [r0, #0x24]
    bx      lr

@ Append `marker` to the log at LOGPTR (clobbers r0-r2).
.macro LOG marker
    ldr     r0, =LOGPTR
    ldr     r1, [r0]
    movs    r2, #\marker
    str     r2, [r1], #4
    str     r1, [r0]
.endm

irq0_handler:
    LOG     0x10
    ldr     r2, =NVIC_ISPR0
    movs    r3, #2
irq0_pend_irq1:
    str     r3, [r2]
    nop
    LOG     0x1F
    bx      lr

irq1_handler:
    LOG     0x11
    bx      lr

memmanage_handler:
    ldr     r0, =REC
    ldr     r2, =SCB_CFSR
    ldr     r1, [r2]
    str     r1, [r0, #0x40]
    str     r1, [r2]                @ W1C
    ldr     r1, [sp, #24]
    str     r1, [r0, #0x44]
    mrs     r1, ipsr
    str     r1, [r0, #0x48]
    ldr     r2, =SCB_MMFAR
    ldr     r1, [r2]
    str     r1, [r0, #0x4C]
    b       return_to_lr

hardfault_handler:
    ldr     r0, =REC
    ldr     r2, =SCB_CFSR
    ldr     r1, [r2]
    str     r1, [r0, #0x50]
    str     r1, [r2]                @ W1C
    ldr     r2, =SCB_HFSR
    ldr     r1, [r2]
    str     r1, [r0, #0x54]
    str     r1, [r2]                @ W1C
    ldr     r1, [sp, #24]
    str     r1, [r0, #0x58]
    @ fall through

@ The stacked PC is not fetchable: resume at the stacked LR (the BLX's
@ return address).
return_to_lr:
    ldr     r1, [sp, #20]
    bic     r1, r1, #1
    str     r1, [sp, #24]
    bx      lr

default_handler:
    b       default_handler

.ltorg
