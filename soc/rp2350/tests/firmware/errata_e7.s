# RP2350-E7 (datasheet D.6.3), Hazard3. Machine mode leaves a critical section for a U-mode task
# while a software interrupt is pending. Reports how often its handler ran during the task.

.equ RISCV_SOFTIRQ, 0xD00001A0
.equ SET_HART0, 1
.equ CLR_HART0, 1 << 8
.equ MIE_MSIE, 1 << 3
.equ MSTATUS_MPIE, 1 << 7

start:
    la t0, trap
    csrw mtvec, t0
    li t0, 0x3fffffff
    csrw pmpaddr0, t0
    li t0, 0x1f
    csrw pmpcfg0, t0
    li s0, 0                        # interrupts
    csrw mstatus, zero              # the critical section
    li t0, MIE_MSIE
    csrw mie, t0
    li t0, RISCV_SOFTIRQ
    li t1, SET_HART0
    sw t1, 0(t0)
.if WORKAROUND
    li t0, MSTATUS_MPIE
    csrw mstatus, t0
.endif
    la t0, task
    csrw mepc, t0
    mret

task:
    li a0, 100
1:  addi a0, a0, -1
    bnez a0, 1b
    ecall

.align 2
trap:
    csrr t0, mcause
    bgez t0, done
    addi s0, s0, 1
    li t0, RISCV_SOFTIRQ
    li t1, CLR_HART0
    sw t1, 0(t0)
    mret

done:
    report s0
    finish
