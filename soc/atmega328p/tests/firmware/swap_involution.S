; AVR swap_involution: SWAP twice returns the original byte
;
; SWAP exchanges the upper and lower nibbles of a register:
;   SWAP(0xAB) = 0xBA, SWAP(SWAP(x)) = x.
;
; This firmware exercises the involution property on a handful of
; representative byte values that together span every nibble pair
; pattern that matters (asymmetric nibbles, palindromic nibbles, all
; zeros, all ones, single-bit set in high/low halves). After two
; SWAPs each register should be back to its original value; the
; intermediate single-SWAP result is also pinned into a sibling
; register so the fixture can prove the swap actually happened (i.e.
; we are not just observing a no-op).
;
; Final state:
;   r0  = 0xAB              ; original, after two SWAPs (involution)
;   r1  = 0xBA              ; intermediate single-SWAP of 0xAB
;   r2  = 0x12              ; original (asymmetric, low-biased)
;   r3  = 0x21              ; intermediate single-SWAP of 0x12
;   r4  = 0x00              ; all-zero edge (single SWAP is identity)
;   r5  = 0x00              ; intermediate single-SWAP of 0x00
;   r6  = 0xFF              ; all-ones edge (single SWAP is identity)
;   r7  = 0xFF              ; intermediate single-SWAP of 0xFF
;   r8  = 0x0F              ; nibbles {0,F} — must flip to 0xF0
;   r9  = 0xF0              ; intermediate single-SWAP of 0x0F
;   SP  = 0x08FF            ; untouched (no PUSH/POP/CALL anywhere)

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; --- Case 1: r0 = 0xAB, asymmetric nibbles ---
    ldi  r16, 0xAB
    mov  r0, r16
    swap r0                ; r0 = 0xBA
    mov  r1, r0            ; r1 captures intermediate single-SWAP
    swap r0                ; r0 = 0xAB (involution)

    ; --- Case 2: r2 = 0x12, low-biased asymmetric ---
    ldi  r16, 0x12
    mov  r2, r16
    swap r2                ; r2 = 0x21
    mov  r3, r2
    swap r2                ; r2 = 0x12

    ; --- Case 3: r4 = 0x00, all-zero edge ---
    ldi  r16, 0x00
    mov  r4, r16
    swap r4                ; r4 = 0x00
    mov  r5, r4
    swap r4                ; r4 = 0x00

    ; --- Case 4: r6 = 0xFF, all-ones edge ---
    ldi  r16, 0xFF
    mov  r6, r16
    swap r6                ; r6 = 0xFF
    mov  r7, r6
    swap r6                ; r6 = 0xFF

    ; --- Case 5: r8 = 0x0F, nibble {0,F} ---
    ldi  r16, 0x0F
    mov  r8, r16
    swap r8                ; r8 = 0xF0
    mov  r9, r8
    swap r8                ; r8 = 0x0F

end:
    rjmp end
