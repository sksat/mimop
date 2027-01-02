# RP2350-E6 (datasheet D.6.2), Hazard3. U-mode gets a table that it may only read and a function
# that it may only execute. Reports the word of the table, the result of the function and a bit
# for each exception cause. Only the store to the table (cause 7) must fault.

.if WORKAROUND
.equ PMP_R, 4                       # the order of hardware/regs/rvcsr.h
.equ PMP_X, 1
.else
.equ PMP_R, 1                       # the order of the privileged specification
.equ PMP_X, 4
.endif
.equ PMP_RWX, 7
.equ NAPOT, 3 << 3

.macro region index, address, size
    li t0, (\address >> 2) | ((\size >> 3) - 1)
    csrw pmpaddr\index, t0
.endm

.equ TABLE, 0x20008000
.equ FUNCTION, 0x20008100

start:
    la t0, trap
    csrw mtvec, t0
    li t0, TABLE
    li t1, 1234
    sw t1, 0(t0)
    li t0, FUNCTION
    la t1, function
    lw t2, 0(t1)
    sw t2, 0(t0)
    lw t2, 4(t1)
    sw t2, 4(t0)
    fence.i
    region 0, TABLE, 256
    region 1, FUNCTION, 256
    region 2, 0, 0x80000000
    li t0, (NAPOT | PMP_R) | (NAPOT | PMP_X) << 8 | (NAPOT | PMP_RWX) << 16
    csrw pmpcfg0, t0
    li s10, 0                       # causes
    la t0, user
    csrw mepc, t0
    csrw mstatus, zero
    mret

user:
    li a0, 0
    li a1, 0
    li t0, TABLE
    la s9, 1f                       # where the handler resumes
    lw a0, 0(t0)
1:  la s9, 1f
    li t0, TABLE
    sw zero, 0(t0)
1:  la s9, 1f
    li t0, FUNCTION
    jalr t0
1:  ecall

function:
    li a1, 42
    ret

.align 2
trap:
    csrr t0, mcause
    li t1, 8                        # ecall from U-mode
    beq t0, t1, done
    li t1, 1
    sll t1, t1, t0
    or s10, s10, t1
    csrw mepc, s9
    mret

done:
    report a0
    report a1
    report s10
    finish
