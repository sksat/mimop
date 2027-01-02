# RP2350-E29 (datasheet D.6.4), Hazard3. Swaps a register with mscratch, as trap handlers do.
# Reports the register and mscratch after it. The debugger sets a breakpoint at `swap`, or as
# the workaround at `before_swap`.

.global before_swap
.global swap

start:
    li t0, 0xA
    csrw mscratch, t0
    li t0, 0xB
before_swap:
    nop
swap:
    csrrw t0, mscratch, t0
    csrr t1, mscratch
    report t0
    report t1
    finish
