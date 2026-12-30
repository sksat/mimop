.section .text
.global __start
__start:
    .org 0x7e00
    clr r30
    clr r31
    ldi r16,3
    out 0x37,r16
    spm
    rcall wait_ready

    ; Install LDI r20,0x42 and RJMP . at the application reset vector.
    ldi r16,0x42
    mov r0,r16
    ldi r16,0xe4
    mov r1,r16
    ldi r16,1
    out 0x37,r16
    spm
    ldi r30,2
    ldi r17,0xff
    mov r0,r17
    ldi r17,0xcf
    mov r1,r17
    out 0x37,r16
    spm
    clr r30
    ldi r16,5
    out 0x37,r16
    spm
    rcall wait_ready
    ldi r16,17
    out 0x37,r16
    spm
    lpm r18,Z+
    cpi r18,0x42
    brne failed
    lpm r18,Z
    cpi r18,0xe4
    brne failed
    jmp __start
failed:
    break
wait_ready:
    in r16,0x37
    sbrc r16,0
    rjmp wait_ready
    ret
