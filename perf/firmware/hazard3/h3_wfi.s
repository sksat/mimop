li a0, 0xd0000000
li a1, 1
sw a1, 0x1a4(a0)
li a1, 128
csrw mie, a1
loop:
    lw a1, 0x1b0(a0)
    addi a1, a1, 1000
    sw a1, 0x1b8(a0)
    sw zero, 0x1bc(a0)
    wfi
    j loop
