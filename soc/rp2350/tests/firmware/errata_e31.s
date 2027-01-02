# RP2350-E31 (datasheet D.6.5), Hazard3. cm.popret pops a frame that reaches past the end of
# SRAM. The handler moves the frame and returns to the instruction. Reports mcause, whether mepc
# is the address of the instruction, and the s0 that it restores.

.option arch, +zcmp

.equ SRAM_END, 0x20082000
.equ FRAME, 0x20008000
.equ RA_AT, 8                       # cm.popret {ra, s0}, 16 loads these in this order
.equ S0_AT, 12

start:
    la t0, trap
    csrw mtvec, t0
    li t0, FRAME
    la t1, returned
    sw t1, RA_AT(t0)
    li t1, 1234
    sw t1, S0_AT(t0)
    li s0, 0
.if WORKAROUND
    li sp, SRAM_END                 # the 16-byte alignment of the psABI
.else
    li sp, SRAM_END - S0_AT         # only the last load is outside
    la t1, returned
    sw t1, RA_AT(sp)
.endif
pop:
    cm.popret {ra, s0}, 16

.align 2
trap:
    csrr t0, mcause
    report t0
    csrr t0, mepc
    la t1, pop
    sub t0, t0, t1
    seqz t0, t0
    report t0
    li sp, FRAME
    mret

.align 2
returned:
    report s0
    finish
