.text
.global _start
_start:
#ifdef polling
    li t0, 0x40021018
    li t1, 4
    sw t1, 0(t0)
    li t0, 0x40010808
1:  lw t1, 0(t0)
    andi t1, t1, 1
    add a0, a0, t1
#else
1:  addi a0, a0, 1
#endif
    j 1b
