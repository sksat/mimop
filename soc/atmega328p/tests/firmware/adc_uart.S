; AVR ADC → UART test: sample ADC0 three times and print each result as
; ASCII hex (4 digits, big-endian) followed by '\n' over USART0.
;
; Target: ATmega328P
;
; Mirrors Arduino's `analogRead(A0)` + `Serial.println(val, HEX)` pattern.
; - USART0 TX enabled (UCSR0B.TXEN0 = 1)
; - ADC enabled with ADPS=7 (/128 prescaler) to make conversion timing well-
;   defined; ADMUX selects ADC0 with REFS=0 (AREF) and right-adjusted result.
; - Test bench injects a known voltage on channel 0 via
;   `sys.adc.set_channel_voltage_mv(0, vin_mv, vref_mv)` which sets the
;   underlying 10-bit code as `vin_mv * 1024 / vref_mv`.
; - We perform three back-to-back conversions (the first one is the
;   25-ADC-clock warmup; subsequent ones are 13 ADC clocks each) and emit
;   "XXXX\n" three times.
;
; No interrupts and no stack are used. SP is left at the reset default
; because we never push, call, or take an IRQ.

#include "uart.inc"

.section .text
.global __start

__start:
    ; --- Stack pointer (RAMEND = 0x08FF) --------------------------------
    ; Required because the hex-emit helper is invoked via RCALL/RET.
    ; Uses OUT to SPL/SPH (I/O port form), matching call_chain.S — the
    ; system layer mirrors these writes into cpu.sp on the same cycle.
    ldi r16, 0xFF
    out 0x3D, r16           ; SPL
    ldi r16, 0x08
    out 0x3E, r16           ; SPH

    ; --- USART0 TX enable -----------------------------------------------
    ; UCSR0B = (1 << TXEN0) = 0x08
    ldi r16, 0x08
    sts 0x00C1, r16         ; UCSR0B

    ; --- ADC setup ------------------------------------------------------
    ; ADMUX = 0: REFS=00 (AREF), ADLAR=0 (right-adjusted), MUX=0 (ADC0)
    ldi r16, 0x00
    sts 0x007C, r16         ; ADMUX

    ; ADCSRA = ADEN | ADPS=7 = 0x80 | 0x07 = 0x87
    ldi r16, 0x87
    sts 0x007A, r16         ; ADCSRA

    ; r24 = remaining sample count (3 samples)
    ldi r24, 3

sample_loop:
    ; --- Start conversion --------------------------------------------
    ; ADCSRA = ADEN | ADSC | ADPS=7 = 0xC7
    ldi r16, 0xC7
    sts 0x007A, r16         ; ADCSRA

wait_done:
    ; Spin until ADSC (bit 6) clears (= conversion complete).
    lds r16, 0x007A         ; ADCSRA
    sbrc r16, 6             ; skip next if ADSC == 0
    rjmp wait_done

    ; --- Read result (low byte FIRST, then high byte) ---------------
    ; Atomic-read convention: reading ADCL latches ADCH until ADCH is read.
    lds r18, 0x0078         ; r18 = ADCL
    lds r19, 0x0079         ; r19 = ADCH (only bits[1:0] are meaningful)

    ; --- Emit 4 ASCII hex digits, MSB nibble first ------------------
    ; Order: ADCH high nibble, ADCH low nibble, ADCL high nibble, ADCL low nibble.

    ; r17 = ADCH high nibble (always 0 for right-adjusted 10-bit, but emit anyway)
    mov r17, r19
    swap r17                ; swap nibbles
    andi r17, 0x0F
    rcall nibble_to_ascii
    uart_send r17         ; UDR0

    ; r17 = ADCH low nibble
    mov r17, r19
    andi r17, 0x0F
    rcall nibble_to_ascii
    uart_send r17

    ; r17 = ADCL high nibble
    mov r17, r18
    swap r17
    andi r17, 0x0F
    rcall nibble_to_ascii
    uart_send r17

    ; r17 = ADCL low nibble
    mov r17, r18
    andi r17, 0x0F
    rcall nibble_to_ascii
    uart_send r17

    ; Newline
    ldi r17, 0x0A
    uart_send r17         ; UDR0

    ; --- Loop control -----------------------------------------------
    dec r24
    brne sample_loop

    ; Spin forever
done:
    rjmp done

; ---------------------------------------------------------------------
; nibble_to_ascii: convert the low nibble of r17 (0..15) to its ASCII
; hex digit ('0'..'9','A'..'F') in r17.
;
; Clobbers: r16 (scratch for the compare immediate).
; r24/r18/r19 preserved (no SREG state relied on by the caller across the call).
; ---------------------------------------------------------------------
nibble_to_ascii:
    cpi r17, 10
    brlo na_digit           ; r17 < 10 → '0' + r17
    ; r17 in [10..15]: 'A' + (r17 - 10) = r17 + 0x37
    subi r17, -0x37          ; r17 += 0x37  (subi with -imm = add)
    ret
na_digit:
    subi r17, -0x30          ; r17 += 0x30 → '0'..'9'
    ret
