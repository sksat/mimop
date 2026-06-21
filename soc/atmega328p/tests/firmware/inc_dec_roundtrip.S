; AVR inc_dec_roundtrip: INC then DEC restores the original value
;
; Replaces `cpu_pbt::arithmetic_sequences::inc_dec_roundtrip`. The
; proptest's random axis is replaced by three representative bytes
; chosen to cover the meaningful cases:
;   * 0x00 — zero, INC clears Z and sets nothing else weird
;   * 0x7F — N/V transition (INC 0x7F = 0x80, sets V and N)
;   * 0xFF — wrap edge (INC 0xFF = 0x00, DEC back to 0xFF)
;
; The composition under test is "INC d; DEC d ≡ identity on Rd",
; which is not a property of either INC or DEC in isolation — both
; touch SREG in non-trivial ways, but the value in Rd round-trips.
;
; Each case stores its starting byte into a distinct result register
; before the INC/DEC pair so the fixture can read the *final* Rd
; back and confirm it equals the original.
;
; Final state:
;   r1  = 0x00   ; inc/dec of 0x00 returns 0x00
;   r2  = 0x7F   ; inc/dec of 0x7F returns 0x7F (covers V/N flip)
;   r3  = 0xFF   ; inc/dec of 0xFF returns 0xFF (covers wrap)

.section .text
.global __start
__start:
    ; SP = 0x08FF (defensive: INC/DEC don't need a stack, but keep
    ; the firmware uniform with the other Phase S-5 fixtures).
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; --- case 1: 0x00 ---
    ldi  r16, 0x00
    mov  r1, r16
    inc  r1
    dec  r1

    ; --- case 2: 0x7F (V/N flip on INC) ---
    ldi  r16, 0x7F
    mov  r2, r16
    inc  r2
    dec  r2

    ; --- case 3: 0xFF (wrap) ---
    ldi  r16, 0xFF
    mov  r3, r16
    inc  r3
    dec  r3

end:
    rjmp end
