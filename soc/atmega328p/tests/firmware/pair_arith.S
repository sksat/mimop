; AVR pair_arith: ADIW/SBIW on X pointer for spaced-write idiom
;
; ADIW (Step 33): 16-bit pair add immediate; SBIW: 16-bit pair sub
; immediate. Both operate on R(d+1):Rd ∈ { R25:R24, R27:R26 (X),
; R29:R28 (Y), R31:R30 (Z) } — typically used to bump pointer
; pairs by small constants without going through ADD/ADC.
;
; This firmware uses ADIW on X to write 3 values at fixed-stride
; addresses (0x0100, 0x0104, 0x0108), then SBIW to step X back
; one stride and verify the middle value via LD X.
;
; Final state:
;   X (R27:R26)     = 0x0104        ; after ADIW +4 ×2 then SBIW −4
;   r20             = 0xBB          ; LD X read-back of SRAM[0x0104]
;   SRAM[0x0100]    = 0xAA
;   SRAM[0x0104]    = 0xBB
;   SRAM[0x0108]    = 0xCC

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; X = 0x0100
    ldi  r26, 0x00
    ldi  r27, 0x01

    ; SRAM[0x0100] = 0xAA
    ldi  r17, 0xAA
    st   X, r17
    ; X += 4 via ADIW
    adiw r26, 4              ; X = 0x0104

    ; SRAM[0x0104] = 0xBB
    ldi  r17, 0xBB
    st   X, r17
    adiw r26, 4              ; X = 0x0108

    ; SRAM[0x0108] = 0xCC
    ldi  r17, 0xCC
    st   X, r17

    ; Step X back by 4 via SBIW, then read back
    sbiw r26, 4              ; X = 0x0104
    ld   r20, X              ; r20 = SRAM[0x0104] = 0xBB

end:
    rjmp end
