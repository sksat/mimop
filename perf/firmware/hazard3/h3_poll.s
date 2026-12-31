li a0, 0x400b0000
delay:
    lw a1, 40(a0)
    li a2, 1000
poll:
    lw a3, 40(a0)
    sub a3, a3, a1
    bltu a3, a2, poll
    j delay
