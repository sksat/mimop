.section .text
.global __start
__start:
    ldi r16, 0xff
    out 0x3d, r16
    ldi r16, 0x08
    out 0x3e, r16
    ldi r16, 8
    sts 0x00c4, r16
    ldi r16, 0
    sts 0x00c5, r16
    ldi r16, 8
    sts 0x00c1, r16
    sbi 0x04, 5
    ldi r30, lo8(ready)
    ldi r31, hi8(ready)
    rcall print
poll:
    sbis 0x09, 2
    rjmp poll
    sbi 0x05, 5
    ldi r30, lo8(led)
    ldi r31, hi8(led)
    rcall print
loop:
    rjmp loop
print:
    lpm r17, Z+
    tst r17
    breq done
wait:
    lds r16, 0x00c0
    sbrs r16, 5
    rjmp wait
    sts 0x00c6, r17
    rjmp print
done:
    ret
ready: .asciz "ready\n"
led: .asciz "led\n"
