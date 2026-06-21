; AVR std_ldd_y_roundtrip: STD Y+q then LDD Y+q across representative q
;
; Replaces `cpu_pbt::displacement_sequences::std_ldd_y_roundtrip`. The
; proptest there checks that for any byte `val` and any `q in 0..64`,
;   STD Y+q, val   ; (Y is base)
;   LDD d,  Y+q
; leaves `d == val` and `Y == base` (Y unchanged by either displaced op).
;
; The Layer 1 ISA spec runner already covers the single-instruction
; semantics of STD/LDD across the full (q, base, val) input space.
; This firmware covers the composition: STD writes through Y+q,
; LDD reads through the same Y+q, the value survives the SRAM
; round-trip, and Y is unchanged through both operations.
;
; Representative q values exercise the 6-bit displacement encoding
; boundaries (q is split across bits 13,11,10 and 2..0 in the opcode):
;   q = 0   ; baseline (no offset, also the STD/LDD vs ST/LD path)
;   q = 1   ; low-nibble bit 0
;   q = 31  ; low-nibble saturated (bits 4..0 set)
;   q = 63  ; full 6-bit max (all displacement bits set)
;
; Each (q, value) pair uses a distinct register to keep the post-state
; observable: r10..r13 hold readbacks, r20..r23 hold the source bytes.
; Y is set to 0x0200 (SRAM) once and is asserted unchanged at the end.
;
; Final state:
;   r10 = 0x11 (LDD Y+0 readback)
;   r11 = 0x22 (LDD Y+1 readback)
;   r12 = 0x33 (LDD Y+31 readback)
;   r13 = 0x44 (LDD Y+63 readback)
;   Y   = 0x0200 (unchanged by STD/LDD displacement ops)
;   SRAM[0x0200] = 0x11, SRAM[0x0201] = 0x22,
;   SRAM[0x021F] = 0x33, SRAM[0x023F] = 0x44

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; Y = 0x0200 (SRAM region)
    ldi  r28, 0x00       ; YL
    ldi  r29, 0x02       ; YH

    ; Source bytes
    ldi  r20, 0x11
    ldi  r21, 0x22
    ldi  r22, 0x33
    ldi  r23, 0x44

    ; STD Y+q at four representative displacements
    std  Y+0,  r20       ; SRAM[0x0200] = 0x11
    std  Y+1,  r21       ; SRAM[0x0201] = 0x22
    std  Y+31, r22       ; SRAM[0x021F] = 0x33
    std  Y+63, r23       ; SRAM[0x023F] = 0x44

    ; LDD Y+q readback into distinct registers
    ldd  r10, Y+0
    ldd  r11, Y+1
    ldd  r12, Y+31
    ldd  r13, Y+63

end:
    rjmp end
