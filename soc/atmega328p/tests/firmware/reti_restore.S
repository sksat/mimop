; AVR reti_restore: verify RETI restores SREG.I after ISR
;
; Step 41's RETI spec asserts that SREG.I ← 1 on RETI (and
; non-I SREG bits are preserved). This firmware drives that
; specifically via real Timer0 hardware:
;
;   1. Main configures Timer0 for a fast OCR0A=2 compare match.
;   2. SEI enables global interrupts.
;   3. Main spins on `r20 != 0x42` waiting for the ISR.
;   4. ISR sets r20 = 0x42 and executes RETI.
;   5. Main detects r20 = 0x42, captures SREG via `IN r21, 0x3F`.
;
; If RETI failed to set SREG.I = 1, future IRQs would be permanently
; masked, and r21's bit 7 would be 0. We assert r21 & 0x80 == 0x80
; on the host side to confirm RETI's I-restoration path.
;
; Vector table layout: 26 vectors × 4 bytes = 104 bytes (0x68).
; TIMER0_COMPA = vector 14, byte addr 0x38.

.section .text
.global __start

; Vector 0 (RESET) — byte addr 0x00
    jmp __start
; Vectors 1-13 — RETI + NOP padding
    .rept 13
    reti
    nop
    .endr
; Vector 14 (TIMER0_COMPA) — byte addr 0x38
    jmp timer0_compa_isr
; Vectors 15-25 — RETI + NOP padding
    .rept 11
    reti
    nop
    .endr

; ---- Main (byte addr 0x68) ----
__start:
    ; Initialize r20 to a sentinel value the ISR will overwrite
    ldi  r20, 0xFF

    ; Configure Timer0: CTC mode (WGM=2)
    ldi  r16, 0x02
    sts  0x0044, r16        ; TCCR0A
    ; OCR0A = 2 (fast first compare match)
    ldi  r16, 2
    sts  0x0047, r16        ; OCR0A
    ; Enable Timer0 Compare A interrupt
    ldi  r16, 0x02
    sts  0x006E, r16        ; TIMSK0
    ; Start Timer0 with no prescaler (CS=1)
    ldi  r16, 0x01
    sts  0x0045, r16        ; TCCR0B

    ; Enable global interrupts (SREG.I ← 1)
    sei

wait_for_isr:
    cpi  r20, 0x42
    breq isr_completed
    rjmp wait_for_isr

isr_completed:
    ; Capture SREG into r21 to prove RETI restored I = 1.
    in   r21, 0x3F           ; SREG (I/O addr 0x3F)

end:
    rjmp end

; ---- ISR ----
timer0_compa_isr:
    ldi  r20, 0x42
    reti
