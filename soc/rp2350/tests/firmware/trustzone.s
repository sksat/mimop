@ Secure and Non-secure code of one image on the RP2350 Cortex-M33
@ (Armv8-M Security Extension, DDI0553). Each check appends words to LOG,
@ which both states can write. trustzone.rs lists what they must be.

.syntax unified
.cpu cortex-m33
.fpu fpv5-sp-d16
.thumb

.equ LOGP,     0x20020000           @ next free word of the log
.equ LOG,      0x20020010
.equ NS_STACK, 0x20030000
.equ S_DATA,   0x20040000           @ Secure memory that holds a secret
.equ SCS,      0xE000E000
.equ SCS_NS,   0xE002E000

@ Append a register to the log. \reg is not r8 or r9.
.macro log reg
    push {r8, r9}
    movw r8, #:lower16:LOGP
    movt r8, #:upper16:LOGP
    ldr r9, [r8]
    str \reg, [r9], #4
    str r9, [r8]
    pop {r8, r9}
.endm

.macro li reg, value
    movw \reg, #:lower16:\value
    movt \reg, #:upper16:\value
.endm

@ Store an immediate at an absolute address. Clobbers r0 and r1.
.macro poke address, value
    li r0, \address
    li r1, \value
    str r1, [r0]
    dsb
    isb
.endm

.macro logword address
    li r0, \address
    ldr r0, [r0]
    log r0
.endm

@ Run an instruction that faults. The handler resumes after it.
.macro faults instruction
    ldr r4, =1f
    \instruction
1:
.endm

@ ---------------------------------------------------------------- Secure
.section .vectors, "ax"
.align 9
s_vectors:
    .word 0x20050000
    .word reset_handler + 1
    .word unexpected + 1            @ 2  NMI
    .word unexpected + 1            @ 3  HardFault
    .word unexpected + 1            @ 4  MemManage
    .word s_bus_fault + 1           @ 5  BusFault
    .word unexpected + 1            @ 6  UsageFault
    .word s_secure_fault + 1        @ 7  SecureFault
    .rept 3
    .word unexpected + 1
    .endr
    .word s_svc + 1                 @ 11 SVCall
    .rept 4
    .word unexpected + 1
    .endr
    .rept 46
    .word unexpected + 1
    .endr
    .word s_irq + 1                 @ IRQ 46
    .rept 5
    .word unexpected + 1
    .endr

.text
.global reset_handler
.thumb_func
reset_handler:
    poke LOGP, LOG
    poke S_DATA, 0x5EC12E7
    poke SCS+0xD88, 0x00F00000      @ CPACR
    poke SCS+0xD24, 0x000F0000      @ SHCSR: every configurable fault

    @ SAU: Non-secure code, the veneers, Non-secure RAM and peripherals.
    .macro region number, first, last, attribute
    poke SCS+0xDD8, \number
    poke SCS+0xDDC, \first
    li r1, (\last - 32)
    orr r1, r1, #\attribute
    li r0, SCS+0xDE0
    str r1, [r0]
    .endm
    region 0, ns_start, ns_end, 1
    region 1, veneers, veneers_end, 3
    region 2, LOGP, NS_STACK, 1
    region 3, 0x40000000, 0x60000000, 1
    poke SCS+0xDD0, 1
    logword SCS+0xDE0               @ RLAR of region 3

    @ 1. Both banks of a register.
    poke SCS_NS+0xD08, ns_vectors
    logword SCS+0xD08
    logword SCS_NS+0xD08
    poke SCS_NS+0xD24, 0x00070000   @ BUSFAULTENA is ignored: BFHFNMINS = 0
    logword SCS_NS+0xD24
    poke SCS+0xD8C, 0x00000C00      @ NSACR: CP10 and CP11
    poke SCS_NS+0xD88, 0x00F00000
    li r0, NS_STACK
    msr msp_ns, r0

    @ 2. A call to Non-secure code and back, with an entry through a veneer.
    li r7, ns_first
    bic r7, r7, #1
    movs r0, #41
    blxns r7
    log r0                          @ 42
    mrs r0, control_ns
    log r0

    @ 3. TT from Secure state.
    .macro logtt instruction, address
    li r1, \address
    \instruction r0, r1
    log r0
    .endm
    logtt tta, ns_start
    logtt tt, S_DATA
    logtt tt, veneers
    logtt ttat, LOGP

    @ 4. Faults that Non-secure code causes.
    li r7, ns_faults
    bic r7, r7, #1
    blxns r7

    @ 5. Secure code enters Non-secure memory without BXNS.
    ldr r4, =1f + 1
    li r7, ns_return
    orr r7, r7, #1
    bx r7
1:  log r7                          @ unchanged

    @ 6. SVCall is banked.
    li r7, ns_svc_call
    bic r7, r7, #1
    blxns r7
    svc 7

    @ 7. A Non-secure interrupt in Secure code sees none of its registers.
    poke SCS+0x384, 0x0000C000      @ ITNS: IRQ 46 and 47 ...
    poke SCS+0x384, 0x00008000      @ ... then IRQ 47 only
    poke SCS+0x104, 0x0000C000      @ ISER1
    logword SCS+0x104
    logword SCS_NS+0x104
    movs r4, #4
    movs r5, #5
    movs r6, #6
    movs r7, #7
    mov r8, #8
    mov r9, #9
    mov r10, #10
    mov r11, #11
    vldr s0, secret
    poke SCS+0x204, 0x00008000      @ ISPR1: IRQ 47
    add r0, r4, r5
    add r0, r0, r6
    add r0, r0, r7
    add r0, r0, r8
    add r0, r0, r9
    add r0, r0, r10
    add r0, r0, r11
    log r0                          @ 60
    vmov r0, s0
    log r0
    @ The same with the FP registers treated as Secure.
    poke SCS+0xF34, 0xC4000000      @ FPCCR: ASPEN, LSPEN, TS
    vldr s16, secret
    poke SCS+0x204, 0x00008000
    vmov r0, s16
    log r0
    poke SCS+0xF34, 0xC0000000

    @ 8. Interrupts of both states in Non-secure code.
    li r7, ns_pend
    bic r7, r7, #1
    blxns r7
    @ And in Secure code: the first saves the callee registers for both.
    cpsid i
    poke SCS+0x204, 0x0000C000
    cpsie i
    isb
    poke SCS+0x42C, 0x00400000      @ IPR11: IRQ 46 = 0x40, IRQ 47 = 0
    cpsid i
    poke SCS+0x204, 0x0000C000
    cpsie i
    isb

    @ 9. AIRCR.PRIS puts Non-secure priority 0 below Secure priority 0x40.
    movs r1, #0x40
    msr basepri, r1
    poke SCS+0x204, 0x0000C000      @ IRQ 47 preempts, IRQ 46 does not
    movs r0, #0x99
    log r0
    poke SCS+0xD0C, 0x05FA4000      @ PRIS
    poke SCS+0x204, 0x00008000
    movs r0, #0x98
    log r0
    movs r1, #0
    msr basepri, r1
    isb

    @ 10. Non-secure handlers that return with a value of their own.
    .macro forge value
    li r0, \value
    li r7, ns_forge
    bic r7, r7, #1
    blxns r7
    .endm
    forge 0xFFFFFFF8                @ a Secure frame without a signature
    forge 0xFFFFFFF9                @ a return from a Secure exception
    forge 0xFFFFFFD8                @ callee registers that were not saved by default

    @ 11. Writes to ACCESSCTRL.
    poke 0x400600A0, 0xACCE00FF     @ UART0
    li r7, ns_accessctrl
    bic r7, r7, #1
    blxns r7
    li r1, 0x40060000
    li r2, 0xACCE00FC
    movs r0, #1
    msr control, r0
    isb
    faults "str r2, [r1, #0xA0]"    @ unprivileged
    str r2, [r1, #0xA0]
    ldr r2, [r1, #0xA0]
    log r2
    li r2, 0xACCE0001
    str r2, [r1]                    @ LOCK.CORE0
    li r2, 0xACCE00FF
    str r2, [r1, #0xA0]             @ ignored
    ldr r2, [r1, #0xA0]
    log r2

    mov r0, sp
    log r0
    mrs r0, msp_ns
    log r0

    .global all_done
    .thumb_func
all_done:
    b all_done

.align 2
secret: .word 0x3FC00000
.ltorg

@ Log SFSR, SFAR when it is valid, EXC_RETURN. Resume at r4 of the faulting code.
.thumb_func
s_secure_fault:
    li r1, SCS+0xDE4
    ldr r0, [r1]
    log r0
    str r0, [r1]
    tst r0, #0x40
    beq 1f
    ldr r2, [r1, #4]
    log r2
1:  tst r0, #6
    beq resume
    log lr
    orr lr, r5, #1                  @ the value that the handler should have used
    bx lr

.thumb_func
s_bus_fault:
    li r1, SCS+0xD28
    ldr r0, [r1]
    log r0
    str r0, [r1]
    ldr r2, [r1, #16]
    log r2
resume:
    log lr
    mrs r0, control
    bic r0, r0, #1
    msr control, r0
    tst lr, #0x40
    ite eq
    mrseq r0, msp_ns
    mrsne r0, msp
    bic r4, r4, #1
    str r4, [r0, #24]
    ldr r1, [r0, #28]               @ leave any IT state
    li r2, 0x0600FC00
    bic r1, r1, r2
    str r1, [r0, #28]
    bx lr

.thumb_func
s_svc:
    log lr
    movs r0, #0x5C
    log r0
    bx lr

.thumb_func
s_irq:
    log lr
    movs r0, #0x46
    log r0
    bx lr

.thumb_func
unexpected:
    mrs r0, ipsr
    movt r0, #0xDEAD
    log r0
    b all_done

@ What a veneer branches to, with an address in Non-secure memory in LR.
.thumb_func
s_service:
    and r1, lr, #1
    log r1                          @ 0: SG cleared it
    mrs r1, ipsr
    log r1
    mrs r1, msp_ns
    log r1
    adds r0, r0, #1
    bxns lr

.thumb_func
s_pend:
    li r1, SCS+0x204
    str r0, [r1]
    dsb
    isb
    bxns lr

@ -------------------------------------------------- Non-secure callable
.section .text.veneers, "ax"
.align 5
veneers:
.thumb_func
veneer:
    sg
    b.w s_service
.thumb_func
pend_veneer:
    sg
    b.w s_pend
.align 5
veneers_end:

@ ------------------------------------------------------------ Non-secure
.section .text.nonsecure, "ax"
.align 9
ns_start:
ns_vectors:
    .word NS_STACK
    .rept 10
    .word ns_unexpected + 1
    .endr
    .word ns_svc + 1                @ 11 SVCall
    .rept 4
    .word ns_unexpected + 1
    .endr
    .rept 47
    .word ns_unexpected + 1
    .endr
    .word ns_irq + 1                @ IRQ 47
    .rept 4
    .word ns_unexpected + 1
    .endr

.thumb_func
ns_first:
    push {r4, lr}
    log lr                          @ FNC_RETURN
    logword SCS+0xD08               @ its own VTOR
    logword SCS_NS+0xD08            @ RAZ
    logword SCS+0xDD0               @ no SAU
    logword SCS+0xD24
    li r1, S_DATA
    tt r0, r1
    log r0
    movs r0, #41
    bl veneer
    pop {r4, pc}

.thumb_func
ns_return:
    bx lr

.thumb_func
ns_faults:
    push {r4, lr}
    li r1, S_DATA
    mov r2, r1
    faults "ldr r2, [r1]"
    log r2                          @ the address: nothing was loaded
    faults "str r1, [r1]"
    @ A call into Secure memory that is not a veneer.
    li r3, (s_service + 1)
    faults "blx r3"
    @ A veneer that does not begin with SG.
    li r3, (veneer + 5)
    faults "blx r3"
    @ The boot RAM and the writes to ACCESSCTRL belong to Secure code.
    li r1, 0x400E0000
    faults "ldr r2, [r1]"
    li r1, 0x40060000
    li r2, 0xACCE00FF
    str r2, [r1, #0xA0]             @ ignored
    ldr r2, [r1, #0xA0]
    log r2
    @ UART0 is Secure.
    li r1, 0x40070000
    faults "ldr r2, [r1, #0x18]"
    pop {r4, pc}

.thumb_func
ns_svc_call:
    push {r4, lr}
    movs r2, #0
    svc 3
    pop {r4, pc}

.thumb_func
ns_forge:
    push {r5, lr}
    mov r2, r0
    svc 4
    movs r0, #0x77
    log r0
    pop {r5, pc}

.thumb_func
ns_accessctrl:
    li r1, 0x40060000
    li r2, 0xACCE0000
    str r2, [r1, #0xA0]             @ only NSU changes
    ldr r2, [r1, #0xA0]
    log r2
    bx lr

.thumb_func
ns_svc:
    log lr
    ldr r1, [sp, #8]
    cbz r1, 1f
    mov r5, lr                      @ for s_secure_fault
    bx r1
1:
    push {r4, lr}
    movs r0, #10
    bl veneer
    log r0
    pop {r4, lr}
    bx lr

.thumb_func
ns_irq:
    log lr
    orr r0, r4, r5
    orr r0, r0, r6
    orr r0, r0, r7
    orr r0, r0, r8
    orr r0, r0, r9
    orr r0, r0, r10
    orr r0, r0, r11
    log r0
    vmov r0, s0
    log r0
    vmov r0, s16
    log r0
    bx lr

.thumb_func
ns_pend:
    push {r4, lr}
    vmov r0, s16
    poke SCS+0x204, 0x0000C000      @ only IRQ 47 is its own
    movs r0, #0x88
    log r0
    poke SCS+0xF00, 46              @ STIR
    movs r0, #0x89
    log r0
    poke SCS+0xF00, 47
    @ Secure code pends both while PRIMASK_NS masks them: IRQ 46 first, then IRQ 47.
    cpsid i
    movw r0, #0xC000
    bl pend_veneer
    movs r0, #0x8A
    log r0
    cpsie i
    isb
    pop {r4, pc}

.thumb_func
ns_unexpected:
    mrs r0, ipsr
    movt r0, #0xBAD
    log r0
    b .

.ltorg
.align 5
ns_end:
