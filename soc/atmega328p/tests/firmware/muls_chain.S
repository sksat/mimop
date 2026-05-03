; AVR muls_chain: signed multiplication MULS in real-firmware idiom
;
; Step 58's MULS spec verifies the implicit-destination machinery
; with signed semantics. This firmware drives MULS twice covering:
;
;   1. Negative × positive: (-3) × 5 = -15 = 0xFFF1 (sign-extended)
;   2. Negative × negative: (-50) × (-2) = 100 = 0x0064
;
; The first case demonstrates that bit 15 of the result is 1 (i.e.
; SREG.C is set when the product is negative); the second shows
; signed × signed → positive with the high byte clear.
;
; Final state (after the 2nd MULS):
;   r0  = 0x64, r1 = 0x00            ; 100 (last result)
;   r20 = 0xF1, r21 = 0xFF           ; -15 stash from first MULS
;   SREG.C = 0                       ; bit 15 of 0x0064 is 0
;   SREG.Z = 0                       ; result is non-zero

.section .text
.global __start
__start:
    ; First MULS: -3 × 5 = -15 = 0xFFF1
    ldi  r16, -3            ; 0xFD = -3 (two's complement)
    ldi  r17, 5
    muls r16, r17           ; r1:r0 = 0xFFF1
    mov  r20, r0            ; stash low byte = 0xF1
    mov  r21, r1            ; stash high byte = 0xFF (sign extension)

    ; Second MULS: -50 × -2 = 100 = 0x0064
    ldi  r16, -50           ; 0xCE
    ldi  r17, -2            ; 0xFE
    muls r16, r17           ; r1:r0 = 0x0064

end:
    rjmp end
