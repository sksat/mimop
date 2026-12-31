; DS40002061B §16.9. Schedule a 1.5 ms pulse every 20 ms at 2 MHz.
.section .text
.global __start
    jmp __start
.org 44
    jmp compare
.org 104
__start:
    sbi 4, 5
    ldi r16, 2
    sts 0x6f, r16
    sts 0x81, r16
    sei
idle:
    rjmp idle
compare:
    sbi 3, 5
    sbis 5, 5
    rjmp low
    sts 0x85, r1
    sts 0x84, r1
    ldi r16, hi8(3000)
    ldi r17, lo8(3000)
    rjmp update
low:
    ldi r16, hi8(40000)
    ldi r17, lo8(40000)
update:
    sts 0x89, r16
    sts 0x88, r17
    reti
