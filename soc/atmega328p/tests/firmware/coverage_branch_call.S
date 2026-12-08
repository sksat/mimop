.file 1 "coverage_branch_call_avr.S"
.section .text
.global __start
.type __start, @function
__start:
    .loc 1 10 0
    ldi r16, 0xff
    .loc 1 11 0
    out 0x3d, r16
    .loc 1 12 0
    ldi r16, 0x08
    .loc 1 13 0
    out 0x3e, r16
    .loc 1 14 0
    ldi r18, 4
    .loc 1 15 0
    ldi r20, 0
loop:
    .loc 1 17 0
    rcall classify
    .loc 1 18 0
    dec r18
    .loc 1 19 0
    brne loop
done:
    rjmp done
.size __start, . - __start
.global classify
.type classify, @function
classify:
    .loc 1 25 0
    mov r19, r18
    .loc 1 26 0
    andi r19, 1
    .loc 1 27 0
    breq even
    .loc 1 28 0
    inc r20
    .loc 1 29 0
    ret
even:
    .loc 1 31 0
    inc r20
    .loc 1 32 0
    inc r20
    .loc 1 33 0
    ret
.size classify, . - classify
