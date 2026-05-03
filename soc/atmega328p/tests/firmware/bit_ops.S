; AVR bit_ops: SBI/CBI on I/O port + BLD/BST register-bit copy
;
; Bit-manipulation primitives in concert:
;   - SBI / CBI (Step 46): single-bit set/clear on lower I/O space
;   - BST       (Step 43): copy register bit → SREG.T
;   - BLD       (Step 43): copy SREG.T       → register bit
;
; Real firmware uses these constantly for GPIO config and inter-bit
; signaling. This program drives all four in the same pattern an
; LED-blinker / port-routing routine would use.
;
; Final state:
;   DDRB.5  = 1  ; SBI 0x04, 5 (PB5 → output)
;   PORTB.5 = 0  ; CBI 0x05, 5 (LED off after the CBI)
;   r16     = 0xAA
;   r17     = 0x10  ; BLD copied SREG.T = 1 to r17[4]
;   SREG.T  = 1

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; DDRB.5 = 1: PB5 → output (SBI on lower I/O)
    sbi  0x04, 5

    ; PORTB.5 = 1: LED on (then we'll clear it)
    sbi  0x05, 5

    ; BST r16, 1: SREG.T ← r16[1]. r16 = 0xAA = 1010_1010, bit 1 = 1.
    ldi  r16, 0xAA
    bst  r16, 1

    ; BLD r17, 4: r17[4] ← SREG.T. Pre.r17 = 0x00 → post = 0x10.
    ldi  r17, 0x00
    bld  r17, 4

    ; PORTB.5 = 0: LED off via CBI
    cbi  0x05, 5

end:
    rjmp end
