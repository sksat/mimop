@ F3 follow-up E2E firmware: WFI sleep woken by a TIMER0 alarm, WFI under
@ PRIMASK, and ICSR status fields read from nested handlers.
@
@ Results are written to REC (word offsets below); the Rust test
@ (`tests/fault_f3_e2e.rs`) resolves the scenario labels from the ELF
@ symbol table.
@
@   +0x00 W1 alarm value (TIMER0 ALARM0, us)  WFI loop
@   +0x04 IRQ0 (TIMER0 alarm 0) entry count
@   +0x08 W2 alarm value                       busy loop
@   +0x0C W3 alarm value                       WFI with PRIMASK = 1
@   +0x20.. stacked PC of IRQ0 entry 1, 2, 3
@   W4 ICSR (IRQ1 = 0x80, IRQ2 = 0x40, IRQ3 = 0xC0):
@   +0x30 in IRQ1 alone   +0x34 in IRQ2 nested in IRQ1, IRQ3 pended
@   +0x38 in IRQ1, BASEPRI = 0x80   +0x3C in IRQ1, BASEPRI = 0
@   +0x40 in IRQ1, PRIMASK = 1      +0x44 IRQ3 entry count
@   +0x60 0x600D600D when every scenario ran

.syntax unified
.cpu cortex-m33
.thumb

.equ REC,          0x2003E000
.equ SCB_ICSR,     0xE000ED04
.equ SCB_VTOR,     0xE000ED08
.equ NVIC_ISER0,   0xE000E100
.equ NVIC_ISPR0,   0xE000E200
.equ NVIC_IPR0,    0xE000E400
.equ TIMER0_ALARM0, 0x400B0010
.equ TIMER0_RAWL,  0x400B0028
.equ TIMER0_INTR,  0x400B003C
.equ TIMER0_INTE,  0x400B0040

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
    .word default_handler + 1       @ 11 SVCall
    .word default_handler + 1       @ 12 DebugMonitor
    .word 0                         @ 13 reserved
    .word default_handler + 1       @ 14 PendSV
    .word default_handler + 1       @ 15 SysTick
    .word irq0_handler + 1          @ 16 IRQ0 (TIMER0 alarm 0)
    .word irq1_handler + 1          @ 17 IRQ1
    .word irq2_handler + 1          @ 18 IRQ2
    .word irq3_handler + 1          @ 19 IRQ3

@ r1 = TIMERAWL + 20 us, written to ALARM0 and to [r4, #\off].
.macro ARM_ALARM off
    ldr     r0, =TIMER0_RAWL
    ldr     r1, [r0]
    adds    r1, #20
    ldr     r0, =TIMER0_ALARM0
    str     r1, [r0]
    str     r1, [r4, #\off]
.endm

.section .text
.global reset_handler
reset_handler:
    ldr     r0, =SCB_VTOR
    ldr     r1, =vectors
    str     r1, [r0]
    ldr     r4, =REC
    ldr     r0, =NVIC_IPR0
    ldr     r1, =0xC0408080         @ IRQ0 0x80, IRQ1 0x80, IRQ2 0x40, IRQ3 0xC0
    str     r1, [r0]
    ldr     r0, =NVIC_ISER0
    movs    r1, #0xF
    str     r1, [r0]
    ldr     r0, =TIMER0_INTE
    movs    r1, #1
    str     r1, [r0]

    @ --- W1: WFI loop woken by the alarm
    ARM_ALARM 0x00
w1_wait:
    wfi
    ldr     r1, [r4, #0x04]
    cmp     r1, #1
    blo     w1_wait

    @ --- W2: the same wait as a busy loop (reference timing)
    ARM_ALARM 0x08
w2_wait:
    ldr     r1, [r4, #0x04]
    cmp     r1, #2
    blo     w2_wait

    @ --- W3: WFI with PRIMASK = 1 wakes; the IRQ is taken after CPSIE
    cpsid   i
    ARM_ALARM 0x0C
w3_wfi:
    wfi
    nop
    nop
    cpsie   i
w3_after:
    ldr     r1, [r4, #0x04]
    cmp     r1, #3
    blo     w3_after

    @ --- W4: ICSR from nested handlers
    ldr     r0, =NVIC_ISPR0
    movs    r1, #2                  @ IRQ1
    str     r1, [r0]
    nop

    ldr     r1, =0x600D600D
    str     r1, [r4, #0x60]
.global all_done
.thumb_func
all_done:
    b       all_done

@ ---------------------------------------------------------------------------

irq0_handler:
    ldr     r0, =TIMER0_INTR
    movs    r1, #1
    str     r1, [r0]                @ W1C alarm 0
    ldr     r0, =REC
    ldr     r1, [r0, #0x04]
    adds    r1, #1
    str     r1, [r0, #0x04]
    ldr     r2, [sp, #24]           @ stacked PC
    adds    r3, r0, #0x1C
    str     r2, [r3, r1, lsl #2]
    bx      lr

irq1_handler:
    ldr     r0, =REC
    ldr     r2, =SCB_ICSR
    ldr     r1, [r2]
    str     r1, [r0, #0x30]
    ldr     r3, =NVIC_ISPR0
    movs    r1, #4                  @ IRQ2 (0x40) preempts
    str     r1, [r3]
    nop
    movs    r1, #0x80
    msr     basepri, r1
    ldr     r1, [r2]
    str     r1, [r0, #0x38]
    movs    r1, #0
    msr     basepri, r1
    ldr     r1, [r2]
    str     r1, [r0, #0x3C]
    cpsid   i
    ldr     r1, [r2]
    str     r1, [r0, #0x40]
    cpsie   i
    bx      lr

irq2_handler:
    ldr     r3, =NVIC_ISPR0
    movs    r1, #8                  @ IRQ3 (0xC0) cannot preempt
    str     r1, [r3]
    ldr     r0, =REC
    ldr     r2, =SCB_ICSR
    ldr     r1, [r2]
    str     r1, [r0, #0x34]
    bx      lr

irq3_handler:
    ldr     r0, =REC
    ldr     r1, [r0, #0x44]
    adds    r1, #1
    str     r1, [r0, #0x44]
    bx      lr

default_handler:
    b       default_handler

.ltorg
