.text
.global __start
__start:
    ldi r16, 5
    sts 0x7b, r16
    ldi r16, 0xa2
    sts 0x7a, r16
    ldi r16, 199
    sts 0x88, r16
    ldi r16, 100
    sts 0x8a, r16
    ldi r16, 9
    sts 0x81, r16
poll:
    lds r16, 0x7a
    sbrs r16, 4
    rjmp poll
    lds r20, 0x78
    lds r21, 0x79
    inc r22
    sts 0x7a, r16
    ldi r16, 4
    out 0x16, r16
    rjmp poll
