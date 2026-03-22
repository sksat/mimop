; AVR Timer2 CTC interrupt test: toggle PB5 on TIMER2_COMPA interrupt.
; Target: ATmega328P
;
; Timer2 CTC mode (WGM=2), no prescaler (CS=1), OCR2A=10.
; TIMER2_COMPA is vector 7 (0-indexed), byte address 0x1C.
;
; Timer2 has a different prescaler table from Timer0/1:
;   CS=1→1, CS=2→8, CS=3→32, CS=4→64, CS=5→128, CS=6→256, CS=7→1024

.section .text
.global __start

; ---- Vector table ----
; Vector 0 (RESET)
    jmp __start
; Vectors 1-6 — unused
    .rept 6
    reti
    nop
    .endr
; Vector 7 (TIMER2_COMPA) — byte addr 0x1C
    jmp timer2_compa_isr
; Vectors 8-25 — unused
    .rept 18
    reti
    nop
    .endr

; ---- Main code ----
__start:
    ; Set PB5 as output
    ldi r16, 0x20
    out 0x04, r16       ; DDRB

    ; PB5 = LOW initially
    ldi r16, 0x00
    out 0x05, r16       ; PORTB

    ; Configure Timer2: CTC mode (WGM=2), timer still stopped
    ldi r16, 0x02       ; WGM bits [1:0] = 10
    sts 0x00B0, r16     ; TCCR2A

    ; OCR2A = 10
    ldi r16, 10
    sts 0x00B3, r16     ; OCR2A

    ; Clear stale interrupt flags
    ldi r16, 0x07
    sts 0x0037, r16     ; TIFR2 (write-1-to-clear)

    ; Enable Timer2 Compare A interrupt
    ldi r16, 0x02       ; OCIE2A = bit 1
    sts 0x0070, r16     ; TIMSK2

    ; Start Timer2: CS=1 (no prescaler)
    ldi r16, 0x01
    sts 0x00B1, r16     ; TCCR2B

    ; Enable global interrupts
    sei

idle:
    rjmp idle

; ---- Timer2 Compare A ISR ----
timer2_compa_isr:
    sbi 0x03, 5         ; Toggle PB5 via PINB write-1-to-toggle
    reti
