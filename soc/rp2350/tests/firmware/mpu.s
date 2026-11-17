@ MPU (PMSAv8) E2E firmware for the RP2350 Cortex-M33.
@
@ Results go to REC (word offsets below); fault handlers append 6-word
@ records at REC + 0x100 (IPSR, CFSR, MMFAR, BFAR, stacked PC, HFSR),
@ W1C CFSR / HFSR, and resume at RESUME (if non-zero, then cleared) or
@ after the faulting instruction. The Rust test (`tests/mpu_e2e.rs`)
@ resolves the labels from the ELF symbol table.
@
@   S1 pico-sdk style init: disable -> MAIR -> region 0 via RNR/RBAR/RLAR,
@      regions 1/2 via the RBAR_A1/A2 aliases (STM) -> enable + DSB/ISB
@      +0x04 MPU_TYPE   +0x08 MPU_CTRL after enabling
@   S2 unprivileged task A on PSP: own RAM store, kernel data load
@      (DACCVIOL), MPU_CTRL store (precise BusFault), code store
@      (DACCVIOL), SVC back to privileged
@      +0x0C task A's stored word   +0x10 CONTROL afterwards
@   S3 context switch: region 1 re-pointed at task B's RAM; task B
@      stores its RAM and faults reading task A's
@      +0x14 task B's stored word
@   S4 XN SRAM: BLX into code copied to task A's RAM (IACCVIOL), then
@      the same call with the MPU disabled   +0x18 its result
@   S5 LDRT from privileged Thread code     +0x1C plain LDR result
@   +0x20 fault record count   +0x00 0x600D600D when done

.syntax unified
.cpu cortex-m33
.thumb

.equ REC,          0x2003E000
.equ RESUME,       0x2003E0F8
.equ FPTR,         0x2003E0FC
.equ SCB_VTOR,     0xE000ED08
.equ SCB_SHCSR,    0xE000ED24
.equ SCB_CFSR,     0xE000ED28
.equ SCB_HFSR,     0xE000ED2C
.equ SCB_MMFAR,    0xE000ED34
.equ SCB_BFAR,     0xE000ED38
.equ MPU_TYPE,     0xE000ED90
.equ MPU_CTRL,     0xE000ED94
.equ MPU_RNR,      0xE000ED98
.equ MPU_RBAR,     0xE000ED9C
.equ MPU_RBAR_A1,  0xE000EDA4
.equ MPU_RBAR_A2,  0xE000EDAC
.equ MPU_MAIR0,    0xE000EDC0

.global task_a_ram
.global task_b_ram
.global kernel_data
.global ram_code
.set task_a_ram,   0x20020000
.set task_b_ram,   0x20020100
.set kernel_data,  0x20020400
.set ram_code,     0x20020080

@ RBAR: AP[2:1] (00 RW priv, 01 RW any, 11 RO any), XN[0]
.equ AP_RW_PRIV,   0x0
.equ AP_RW_ANY,    0x2
.equ AP_RO_ANY,    0x6
.equ XN,           0x1

.section .vectors, "ax"
.align 2
vectors:
    .word 0x20040000                @ 0  initial SP
    .word reset_handler + 1         @ 1  reset
    .word fault_handler + 1         @ 2  NMI
    .word fault_handler + 1         @ 3  HardFault
    .word fault_handler + 1         @ 4  MemManage
    .word fault_handler + 1         @ 5  BusFault
    .word fault_handler + 1         @ 6  UsageFault
    .word 0, 0, 0, 0                @ 7-10 reserved
    .word svc_handler + 1           @ 11 SVCall

.section .text
.global reset_handler
reset_handler:
    ldr     r0, =SCB_VTOR
    ldr     r1, =vectors
    str     r1, [r0]
    ldr     r4, =REC
    ldr     r0, =FPTR
    ldr     r1, =REC + 0x100
    str     r1, [r0]
    ldr     r0, =SCB_SHCSR
    ldr     r1, =0x30000            @ MEMFAULTENA | BUSFAULTENA
    str     r1, [r0]

    @ --- S1: SDK-style MPU init
    ldr     r0, =MPU_TYPE
    ldr     r1, [r0]
    str     r1, [r4, #0x04]
    ldr     r0, =MPU_CTRL
    movs    r1, #0
    str     r1, [r0]
    dsb
    isb
    ldr     r0, =MPU_MAIR0
    ldr     r1, =0x444              @ attr0/1/2 = Normal non-cacheable
    str     r1, [r0]
    @ region 0: this firmware (code + literals), RO any, executable
    ldr     r0, =MPU_RNR
    movs    r1, #0
    str     r1, [r0]
    ldr     r0, =MPU_RBAR
    ldr     r1, =0x20000000 | AP_RO_ANY
    ldr     r2, =0x20000FE0 | 1
    str     r1, [r0]
    str     r2, [r0, #4]
    @ region 1 (alias A1): task A RAM, RW any, XN
    ldr     r0, =MPU_RBAR_A1
    ldr     r1, =task_a_ram | AP_RW_ANY | XN
    ldr     r2, =(task_a_ram + 0xE0) | 1
    stmia   r0, {r1, r2}
    @ region 2 (alias A2): kernel data, RW privileged, XN
    ldr     r0, =MPU_RBAR_A2
    ldr     r1, =kernel_data | AP_RW_PRIV | XN
    ldr     r2, =(kernel_data + 0xE0) | 1
    stmia   r0, {r1, r2}
    ldr     r0, =MPU_CTRL
    movs    r1, #5                  @ ENABLE | PRIVDEFENA
    str     r1, [r0]
    dsb
    isb
    ldr     r1, [r0]
    str     r1, [r4, #0x08]

    @ --- S2: unprivileged task A
    ldr     r0, =task_a_ram + 0x100
    msr     psp, r0
    movs    r0, #3                  @ nPRIV | SPSEL
    msr     control, r0
    isb
    ldr     r1, =task_a_ram
    ldr     r2, =0x7A5C
    str     r2, [r1]
    ldr     r1, =kernel_data
s2_kload:
    ldr     r2, [r1]
    ldr     r1, =MPU_CTRL
    movs    r2, #0
s2_mpu_store:
    str     r2, [r1]
    ldr     r1, =vectors
s2_code_store:
    str     r2, [r1]
    svc     #0                      @ privileged again (still on PSP)
    movs    r0, #0
    msr     control, r0             @ back to MSP
    isb
    mrs     r0, control
    str     r0, [r4, #0x10]
    ldr     r1, =task_a_ram
    ldr     r0, [r1]
    str     r0, [r4, #0x0C]

    @ --- S3: switch region 1 to task B's RAM and run task B
    ldr     r0, =MPU_RNR
    movs    r1, #1
    str     r1, [r0]
    ldr     r0, =MPU_RBAR
    ldr     r1, =task_b_ram | AP_RW_ANY | XN
    ldr     r2, =(task_b_ram + 0xE0) | 1
    stmia   r0, {r1, r2}
    dsb
    isb
    ldr     r0, =task_b_ram + 0x100
    msr     psp, r0
    movs    r0, #3
    msr     control, r0
    isb
    ldr     r1, =task_b_ram
    ldr     r2, =0xB0B0
    str     r2, [r1]
    ldr     r1, =task_a_ram
s3_task_b_reads_a:
    ldr     r2, [r1]
    svc     #0
    movs    r0, #0
    msr     control, r0
    isb
    ldr     r1, =task_b_ram
    ldr     r0, [r1]
    str     r0, [r4, #0x14]
    @ region 1 back to task A
    ldr     r0, =MPU_RBAR
    ldr     r1, =task_a_ram | AP_RW_ANY | XN
    ldr     r2, =(task_a_ram + 0xE0) | 1
    stmia   r0, {r1, r2}
    dsb
    isb

    @ --- S4: XN SRAM
    ldr     r1, =ram_code
    ldr     r2, =0x205AF645         @ movw r0, #0x5A5A
    str     r2, [r1]
    ldr     r2, =0x00004770         @ bx lr
    str     r2, [r1, #4]
    ldr     r0, =RESUME
    ldr     r1, =s4_after
    str     r1, [r0]
    ldr     r3, =ram_code + 1
    blx     r3                      @ IACCVIOL, resumes at s4_after
s4_after:
    ldr     r0, =MPU_CTRL
    movs    r1, #0
    str     r1, [r0]
    dsb
    isb
    movs    r0, #0
    blx     r3                      @ MPU off: SRAM is executable
    str     r0, [r4, #0x18]
    ldr     r0, =MPU_CTRL
    movs    r1, #5
    str     r1, [r0]
    dsb
    isb

    @ --- S5: LDRT from privileged Thread code
    ldr     r1, =kernel_data
    ldr     r2, =0x1DEA
    str     r2, [r1]
    ldr     r3, [r1]
    str     r3, [r4, #0x1C]
s5_ldrt:
    ldrt    r3, [r1]

    ldr     r0, =0x600D600D
    str     r0, [r4, #0x00]
.global all_done
all_done:
    b       .

@ SVC: drop back to privileged Thread mode.
svc_handler:
    mrs     r0, control
    bic     r0, r0, #1
    msr     control, r0
    bx      lr

@ HardFault / MemManage / BusFault / UsageFault: record and resume.
fault_handler:
    tst     lr, #4
    ite     eq
    mrseq   r12, msp
    mrsne   r12, psp
    ldr     r0, =FPTR
    ldr     r1, [r0]
    mrs     r2, ipsr
    str     r2, [r1, #0]
    ldr     r3, =SCB_CFSR
    ldr     r2, [r3]
    str     r2, [r1, #4]
    str     r2, [r3]
    ldr     r3, =SCB_MMFAR
    ldr     r2, [r3]
    str     r2, [r1, #8]
    ldr     r3, =SCB_BFAR
    ldr     r2, [r3]
    str     r2, [r1, #12]
    ldr     r2, [r12, #24]
    str     r2, [r1, #16]
    ldr     r3, =SCB_HFSR
    ldr     r2, [r3]
    str     r2, [r1, #20]
    str     r2, [r3]
    adds    r1, #24
    str     r1, [r0]
    ldr     r0, =REC
    ldr     r1, [r0, #0x20]
    adds    r1, #1
    str     r1, [r0, #0x20]
    ldr     r0, =RESUME
    ldr     r1, [r0]
    cbz     r1, 1f
    movs    r2, #0
    str     r2, [r0]
    str     r1, [r12, #24]
    bx      lr
1:  ldr     r1, [r12, #24]
    ldrh    r2, [r1]
    lsrs    r2, r2, #11
    cmp     r2, #0x1D
    ite     hs
    addhs   r1, r1, #4
    addlo   r1, r1, #2
    str     r1, [r12, #24]
    bx      lr
