; AVR mul_chain: exercise MUL in a real-firmware idiom
;
; Computes 12 × 17 = 204 (= 0xCC) using MUL Rd, Rr. Result in R1:R0.
; Then computes 200 × 200 = 40000 (= 0x9C40) which exercises the
; >0xFF path and produces a non-zero R1 (high byte).
;
; Final state:
;   r0 = 0x40, r1 = 0x9C   ; second MUL result (40000 = 0x9C40)
;   r20 = 0xCC             ; first MUL result (12*17=204) saved
;   SREG.C = 1             ; bit 15 of 0x9C40 is set
;   SREG.Z = 0             ; result is non-zero

.section .text
.global __start
__start:
    ; First MUL: 12 × 17 = 204 (low byte only)
    ldi  r16, 12
    ldi  r17, 17
    mul  r16, r17           ; r1:r0 = 0x00CC
    mov  r20, r0            ; stash low byte = 0xCC

    ; Second MUL: 200 × 200 = 40000 = 0x9C40 (low + high bytes)
    ldi  r16, 200
    ldi  r17, 200
    mul  r16, r17           ; r1:r0 = 0x9C40

end:
    rjmp end
