# RP2350-E3 (datasheet D.1.1), Hazard3. Machine mode grants GPIO8 to U-mode, which configures the
# pads of GPIO8 and GPIO0. Reports the pad registers of GPIO0 and GPIO8.

.equ RESETS_CLR, 0x40023000
.equ ACCESSCTRL, 0x40060000
.equ GPIO_NSMASK0, 0x0C
.equ PADS_ACCESS, 0x70
.equ PADS, 0x40038004
.equ GRANTED, 1 << 8
.equ CONFIG, 0x42                   # input enable, Schmitt trigger, no isolation

start:
    la t0, trap
    csrw mtvec, t0
    li t0, 0x3fffffff
    csrw pmpaddr0, t0
    li t0, 0x1f
    csrw pmpcfg0, t0
    li t0, RESETS_CLR
    li t1, 1 << 9                   # PADS_BANK0
    sw t1, 0(t0)
    li t0, ACCESSCTRL
    li t1, GRANTED
    sw t1, GPIO_NSMASK0(t0)
.if WORKAROUND
    li t1, 0xacce00fc               # clear NSP and NSU
.else
    li t1, 0xacce00ff
.endif
    sw t1, PADS_ACCESS(t0)
    la t0, user
    csrw mepc, t0
    csrw mstatus, zero
    mret

user:
    li a1, CONFIG
    li a0, 0
    jal configure
    li a0, 8
    jal configure
    li a7, 0
    ecall

configure:                          # a0: pin, a1: value
.if WORKAROUND
    li a7, 1
    ecall
.endif
    slli t0, a0, 2                  # must not reach a pad while PADS_BANK0 is closed
    li t1, PADS
    add t0, t0, t1
    sw a1, 0(t0)
    ret

.align 2
trap:
    csrr t0, mcause
    li t1, 8                        # ecall from U-mode
    bne t0, t1, resume
    beqz a7, done
    li t0, GRANTED
    srl t0, t0, a0
    andi t0, t0, 1
    beqz t0, resume
    slli t0, a0, 2
    li t1, PADS
    add t0, t0, t1
    sw a1, 0(t0)
resume:
    csrr t0, mepc
    addi t0, t0, 4
    csrw mepc, t0
    mret

done:
    li t0, PADS
    lw t1, 0(t0)
    report t1
    lw t1, 32(t0)
    report t1
    finish
