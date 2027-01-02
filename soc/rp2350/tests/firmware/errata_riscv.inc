# Common part of the RISC-V errata_*.s firmware, see errata.inc. WORKAROUND is defined before it.

.equ COUNT, 0x20010000
.equ REPORT, 0x20010004

# Append a register to the report. Reserves s11.
.macro report reg
    sw \reg, 0(s11)
    addi s11, s11, 4
.endm

.macro finish
    li t0, REPORT
    sub t0, s11, t0
    srli t0, t0, 2
    li t1, COUNT
    sw t0, 0(t1)
    j .
.endm

.option norvc                       # handlers step over an instruction with mepc + 4
    li sp, 0x20020000
    li s11, REPORT
    j start
