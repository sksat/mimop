; AVR bst_bld_roundtrip: BST↔BLD T-flag transit, representative cases.
;
; Replaces `cpu_pbt::bit_ops_sequences::bst_bld_roundtrip`. The proptest
; randomised (val, bit); the composition under test is the T-flag transit
; pipeline:
;
;   BST  Rs, b1   → SREG.T ← Rs[b1]
;   BLD  Rd, b2   → Rd[b2] ← SREG.T   (other bits of Rd untouched)
;
; What single-instruction Layer 1 specs cover individually:
;   - BST: copies one register bit into SREG.T (and only T).
;   - BLD: writes SREG.T into one register bit (and only that bit).
;
; What this firmware verifies that they don't, in isolation:
;   - The T flag actually survives between the two instructions
;     (no clobber from intervening register-file state).
;   - BLD preserves the *other* bits of Rd whether T is 1 (set into a
;     pre-zero target) or 0 (clear into a pre-all-ones target).
;
; Representative cases (val = 0xA5 = 1010_0101):
;   case A: BST r4,0 (T=1) → BLD r10 (init 0x00), 3      ⇒ r10 = 0x08
;   case B: BST r4,1 (T=0) → BLD r11 (init 0xFF), 0      ⇒ r11 = 0xFE
;   case C: BST r4,7 (T=1) → BLD r12 (init 0x00), 7      ⇒ r12 = 0x80
;   case D: BST r4,6 (T=0) → BLD r13 (init 0xFF), 4      ⇒ r13 = 0xEF
;
; Final SREG.T comes from the last BST (r4,6 ⇒ T=0).

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; Source register r4 = 0xA5 (1010_0101)
    ldi  r16, 0xA5
    mov  r4, r16

    ; --- case A: T=1 (r4[0]=1), set into r10[3] ---
    ldi  r16, 0x00
    mov  r10, r16
    bst  r4, 0
    bld  r10, 3

    ; --- case B: T=0 (r4[1]=0), clear r11[0] of an all-ones target ---
    ldi  r16, 0xFF
    mov  r11, r16
    bst  r4, 1
    bld  r11, 0

    ; --- case C: T=1 (r4[7]=1), set into r12[7] ---
    ldi  r16, 0x00
    mov  r12, r16
    bst  r4, 7
    bld  r12, 7

    ; --- case D: T=0 (r4[6]=0), clear r13[4] of an all-ones target ---
    ldi  r16, 0xFF
    mov  r13, r16
    bst  r4, 6
    bld  r13, 4

end:
    rjmp end
