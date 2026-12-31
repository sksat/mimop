li a0, 1
li a1, 17
loop:
    add a0, a0, a1
    slli a2, a0, 5
    xor a1, a1, a2
    srli a2, a1, 7
    add a0, a0, a2
    xor a1, a1, a0
    j loop
