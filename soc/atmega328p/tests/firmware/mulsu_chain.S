; AVR mulsu_chain: signed × unsigned multiplication MULSU
;
; Step 59's MULSU treats Rd as i8 and Rr as u8. This firmware
; covers two cases that distinguish the mixed-sign semantics from
; pure signed (MULS) or pure unsigned (MUL):
;
;   1. (-3 i8) × (200 u8) = -600 = 0xFDA8 (16-bit two's complement)
;      A pure unsigned MUL would give 0x32D8 (= 13016).
;      A pure signed MULS would treat 200 as -56, giving 168.
;      Only MULSU produces -600.
;   2. (50 i8) × (200 u8) = 10000 = 0x2710
;      Both bytes non-zero; positive result.
;
; Final state:
;   r0 = 0x10, r1 = 0x27       ; 10000 (last result)
;   r20 = 0xA8, r21 = 0xFD     ; -600 stash from first MULSU
;   SREG.C = 0                 ; bit 15 of 0x2710 is 0
;   SREG.Z = 0

.section .text
.global __start
__start:
    ; First MULSU: -3 (i8) × 200 (u8) = -600 = 0xFDA8
    ldi  r16, -3            ; 0xFD = -3 signed
    ldi  r17, 200           ; 0xC8 = 200 unsigned
    mulsu r16, r17          ; r1:r0 = 0xFDA8
    mov  r20, r0            ; stash 0xA8
    mov  r21, r1            ; stash 0xFD

    ; Second MULSU: 50 (i8) × 200 (u8) = 10000 = 0x2710
    ldi  r16, 50            ; 0x32
    ldi  r17, 200           ; 0xC8
    mulsu r16, r17          ; r1:r0 = 0x2710

end:
    rjmp end
