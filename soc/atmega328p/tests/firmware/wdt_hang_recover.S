; Guard is the byte at data address 0x0280, visible to the host fault script.
.equ MCUSR, 0x54
.equ WDTCSR, 0x60
.equ UCSR0A, 0xC0
.equ UCSR0B, 0xC1
.equ UDR0, 0xC6
.equ GUARD, 0x0280

.section .text
.global __start
__start:
    ldi r16, 0xff
    out 0x3d, r16
    ldi r16, 0x08
    out 0x3e, r16
    lds r17, MCUSR
    ldi r16, 0
    sts MCUSR, r16
    wdr
    ldi r16, 0x18
    sts WDTCSR, r16
    ldi r16, 0
    sts WDTCSR, r16
    ldi r16, 0x08
    sts UCSR0B, r16
    sbrc r17, 3
    rjmp recovered
    ldi r30, lo8(boot_message)
    ldi r31, hi8(boot_message)
    rjmp announce
recovered:
    ldi r30, lo8(reset_message)
    ldi r31, hi8(reset_message)
announce:
    rcall print
    wdr
    ldi r16, 0x18
    sts WDTCSR, r16
    ldi r16, 0x08
    sts WDTCSR, r16
    ldi r16, 0xa5
    sts GUARD, r16
    ldi r30, lo8(running_message)
    ldi r31, hi8(running_message)
    rcall print
main_loop:
    lds r16, GUARD
    cpi r16, 0xa5
    brne hung
    wdr
    rjmp main_loop
hung:
    rjmp hung
print:
    lpm r16, Z+
    tst r16
    breq print_done
wait_udre:
    lds r18, UCSR0A
    sbrs r18, 5
    rjmp wait_udre
    sts UDR0, r16
    rjmp print
print_done:
    ret
boot_message: .asciz "boot\n"
reset_message: .asciz "wdt reset\n"
running_message: .asciz "running\n"
