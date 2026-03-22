; AVR Timer0 CTC interrupt test: toggle PB5 on TIMER0_COMPA interrupt.
; Target: ATmega328P
;
; Vector table at address 0x0000 (26 vectors × 4 bytes = 104 bytes).
; TIMER0_COMPA is vector 14 (0-indexed), byte address 0x38.
;
; Timer0 CTC mode (WGM=2), no prescaler (CS=1), OCR0A=10.
; Every 11 timer clocks, compare match fires → ISR toggles PB5.

.section .text
.global __start

; ---- Vector table ----
; Vector 0 (RESET) — byte addr 0x00
    jmp __start
; Vectors 1-13 — unused, RETI + NOP padding (each vector = 2 words)
    .rept 13
    reti
    nop
    .endr
; Vector 14 (TIMER0_COMPA) — byte addr 0x38
    jmp timer0_compa_isr
; Vectors 15-25 — unused
    .rept 11
    reti
    nop
    .endr

; ---- Main code (byte addr 0x68) ----
__start:
    ; Set PB5 as output
    ldi r16, 0x20
    out 0x04, r16       ; DDRB

    ; PB5 = LOW initially
    ldi r16, 0x00
    out 0x05, r16       ; PORTB

    ; Configure Timer0: CTC mode (WGM=2) — timer still stopped (CS=0)
    ldi r16, 0x02       ; WGM bits [1:0] = 10
    sts 0x0044, r16     ; TCCR0A

    ; OCR0A = 10 (compare match at TCNT0=10)
    ldi r16, 10
    sts 0x0047, r16     ; OCR0A

    ; Clear any stale interrupt flags
    ldi r16, 0x07
    sts 0x0035, r16     ; TIFR0 (write-1-to-clear all flags)

    ; Enable Timer0 Compare A interrupt
    ldi r16, 0x02       ; OCIE0A = bit 1
    sts 0x006E, r16     ; TIMSK0

    ; Start Timer0: no prescaler (CS=1) — programmed last so OCR0A is ready
    ldi r16, 0x01
    sts 0x0045, r16     ; TCCR0B

    ; Enable global interrupts
    sei

    ; Idle loop — interrupts do the work
idle:
    rjmp idle

; ---- Timer0 Compare A ISR ----
timer0_compa_isr:
    sbi 0x03, 5         ; Toggle PB5 via PINB write-1-to-toggle
    reti
