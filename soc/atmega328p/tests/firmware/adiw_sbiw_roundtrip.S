; AVR adiw_sbiw_roundtrip: 16-bit ADIW/SBIW round-trip across register pairs.
;
; Replaces `cpu_pbt::wide_arith_sequences::adiw_sbiw_roundtrip`. The
; original proptest swept random (lo, hi) and K in 0..64 across the
; r25:r24 pair only. We pin two representative cases that together
; cover the meaningful axes:
;
;   Case A — r25:r24, K=0x2A, initial 0xBEEF.
;     0xBEEF + 0x2A = 0xBF19 (low byte carries, high byte +1),
;     then 0xBF19 - 0x2A = 0xBEEF (low byte borrows, high byte -1).
;     Exercises BOTH inter-byte propagation directions in one pair.
;
;   Case B — r31:r30 (Z pair), K=0x20, initial 0x12F0.
;     0x12F0 + 0x20 = 0x1310 (low byte wraps 0xF0->0x10, carry into hi),
;     then 0x1310 - 0x20 = 0x12F0 (borrow restores hi).
;     Confirms ADIW/SBIW work on a non-r25:r24 pair (encoding uses
;     d=24..30 step 2; the original proptest only hit d=24).
;
; Both cases must leave the pair bit-identical to its initial value.
;
; Final state:
;   r24 = 0xEF, r25 = 0xBE   ; Case A round-tripped
;   r30 = 0xF0, r31 = 0x12   ; Case B round-tripped
;   SP  = 0x08FF              ; never touched

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; ---- Case A: r25:r24, K=0x2A, 0xBEEF round-trip ----
    ldi  r24, 0xEF
    ldi  r25, 0xBE
    adiw r24, 0x2A
    sbiw r24, 0x2A

    ; ---- Case B: r31:r30 (Z), K=0x20, 0x12F0 round-trip ----
    ldi  r30, 0xF0
    ldi  r31, 0x12
    adiw r30, 0x20
    sbiw r30, 0x20

end:
    rjmp end
