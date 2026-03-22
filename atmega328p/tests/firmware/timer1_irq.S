; AVR Timer1 CTC interrupt test: toggle PB5 on TIMER1_COMPA interrupt.
; Target: ATmega328P
;
; Timer1 CTC mode (WGM=4), no prescaler (CS=1), OCR1A=0x000A (10).
; Every 11 timer clocks, compare match fires → ISR toggles PB5.
;
; Also tests 16-bit register writes via TEMP (OCR1AH then OCR1AL).

.section .text
.global __start

; ---- Vector table ----
; Vector 0 (RESET) — byte addr 0x00
    jmp __start
; Vectors 1-10 — unused
    .rept 10
    reti
    nop
    .endr
; Vector 11 (TIMER1_COMPA) — byte addr 0x2C
    jmp timer1_compa_isr
; Vectors 12-25 — unused
    .rept 14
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

    ; Timer1 CTC mode: WGM=4 → TCCR1A=0x00 (timer still stopped, CS=0)
    ldi r16, 0x00
    sts 0x0080, r16     ; TCCR1A

    ; OCR1A = 0x000A (16-bit write: high byte first via TEMP)
    ldi r16, 0x00
    sts 0x0089, r16     ; OCR1AH (buffers in TEMP)
    ldi r16, 10
    sts 0x0088, r16     ; OCR1AL (commits: OCR1A = 0x000A)

    ; Clear any stale interrupt flags
    ldi r16, 0x07
    sts 0x0036, r16     ; TIFR1 (write-1-to-clear all flags)

    ; Enable Timer1 Compare A interrupt
    ldi r16, 0x02       ; OCIE1A = bit 1
    sts 0x006F, r16     ; TIMSK1

    ; Start Timer1: WGM[3:2]=01 (CTC), CS=1 — programmed last so OCR1A is ready
    ; TCCR1B: bits 4:3 = 01 (WGM), bits 2:0 = 001 (CS) = 0x09
    ldi r16, 0x09
    sts 0x0081, r16     ; TCCR1B

    ; Enable global interrupts
    sei

    ; Idle loop
idle:
    rjmp idle

; ---- Timer1 Compare A ISR ----
timer1_compa_isr:
    sbi 0x03, 5         ; Toggle PB5 via PINB write-1-to-toggle
    reti
