.text
.global __start
    jmp __start
.org 0x24
    inc r20
    reti
__start:
    tst r18
    brne configure
    ldi r18, 7
configure:
    ldi r16, 32
    sts 0xb6, r16
    ldi r16, 5
    sts 0xb1, r16
wait:
    lds r16, 0xb6
    andi r16, 31
    brne wait
    ldi r16, 1
    sts 0x70, r16
    out 0x33, r18
    sei
loop:
    sleep
    ; Wait through a TOSC edge before sleeping again.
    ldi r16, 0
    sts 0xb0, r16
sync:
    lds r16, 0xb6
    sbrc r16, 1
    rjmp sync
    rjmp loop
