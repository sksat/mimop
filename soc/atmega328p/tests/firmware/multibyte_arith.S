; AVR multibyte_arith: 16-bit ADD/ADC and SUB/SBCI carry chains
;
; AVR is an 8-bit MCU; multi-byte arithmetic propagates the carry
; through ADC (add-with-carry) on the upper bytes, and the borrow
; through SBCI (subtract-immediate-with-carry). This firmware
; exercises both directions in a real program so the executor's
; carry/borrow plumbing is verified end-to-end (each individual
; instruction is already covered by the Step 31 imm-form spec).
;
; Computation:
;   A = 0x12FF
;   A = A + 0x0001  →  0x1300   (low byte carries into high)
;   A = A - 0x0001  →  0x12FF   (low byte borrows from high)
;
; Final observable state (firmware_e2e.rs asserts on these):
;   r20 = 0x00, r21 = 0x13   ; intermediate after ADD/ADC
;   r22 = 0xFF, r23 = 0x12   ; intermediate after SUBI/SBCI
;   r16 = 0xFF, r17 = 0x12   ; final A (low / high)

.section .text
.global __start
__start:
    ; A in (r17:r16) = 0x12FF
    ldi  r16, 0xFF          ; A_lo
    ldi  r17, 0x12          ; A_hi

    ; Add 0x0001 → expected 0x1300 with carry from low byte
    ldi  r18, 0x01          ; B_lo
    ldi  r19, 0x00          ; B_hi
    add  r16, r18           ; r16 = 0xFF + 0x01 = 0x00, C=1
    adc  r17, r19           ; r17 = 0x12 + 0x00 + 1 = 0x13

    ; Stash intermediate ADD/ADC result
    mov  r20, r16           ; r20 = 0x00
    mov  r21, r17           ; r21 = 0x13

    ; Subtract 0x0001 immediate → expected 0x12FF (back to original)
    subi r16, 0x01          ; r16 = 0x00 - 0x01 = 0xFF, borrow
    sbci r17, 0x00          ; r17 = 0x13 - 0x00 - 1 = 0x12

    ; Stash final SUBI/SBCI result
    mov  r22, r16           ; r22 = 0xFF
    mov  r23, r17           ; r23 = 0x12

end:
    rjmp end
