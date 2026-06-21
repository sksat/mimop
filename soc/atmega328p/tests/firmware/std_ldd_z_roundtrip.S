; AVR std_ldd_z_roundtrip: STD Z+q then LDD Z+q across representative q
;
; Replaces `cpu_pbt::displacement_sequences::std_ldd_z_roundtrip`. Same
; composition as `std_ldd_y_roundtrip`, but exercising the Z-pointer
; (R31:R30) encoding path. STD/LDD have separate opcode bit for the
; Y vs Z pointer selection, so Y and Z need independent firmware
; coverage even though the displacement semantics are identical.
;
; Layer 1 covers single-instruction STD Z+q / LDD Z+q across all
; (q, base, val) inputs; this firmware verifies composition: STD writes
; via Z+q, LDD reads via Z+q, the SRAM round-trip preserves the byte,
; and Z is unchanged through both operations.
;
; Same representative q values as the Y variant (0, 1, 31, 63) to
; cover the 6-bit displacement encoding boundaries.
;
; Final state:
;   r10 = 0xA1 (LDD Z+0 readback)
;   r11 = 0xB2 (LDD Z+1 readback)
;   r12 = 0xC3 (LDD Z+31 readback)
;   r13 = 0xD4 (LDD Z+63 readback)
;   Z   = 0x0300 (unchanged by STD/LDD displacement ops)
;   SRAM[0x0300] = 0xA1, SRAM[0x0301] = 0xB2,
;   SRAM[0x031F] = 0xC3, SRAM[0x033F] = 0xD4

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; Z = 0x0300 (SRAM region, distinct from the Y test's base)
    ldi  r30, 0x00       ; ZL
    ldi  r31, 0x03       ; ZH

    ; Source bytes (distinct from Y firmware so confusion across the
    ; two fixtures shows up as a value mismatch, not a silent pass).
    ldi  r20, 0xA1
    ldi  r21, 0xB2
    ldi  r22, 0xC3
    ldi  r23, 0xD4

    ; STD Z+q at four representative displacements
    std  Z+0,  r20       ; SRAM[0x0300] = 0xA1
    std  Z+1,  r21       ; SRAM[0x0301] = 0xB2
    std  Z+31, r22       ; SRAM[0x031F] = 0xC3
    std  Z+63, r23       ; SRAM[0x033F] = 0xD4

    ; LDD Z+q readback into distinct registers
    ldd  r10, Z+0
    ldd  r11, Z+1
    ldd  r12, Z+31
    ldd  r13, Z+63

end:
    rjmp end
