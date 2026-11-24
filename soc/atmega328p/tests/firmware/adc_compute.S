; Evaluation workload: Arduino-style analogRead() polling with CPU work while
; each conversion runs, and the low result byte sent over USART0 when the
; transmitter is ready.  No interrupts.
; ADC: AVcc reference, ADC0, prescaler /128 (one conversion = 13 * 128 =
; 1664 CPU cycles after the first).  USART0: 9600 baud TX.
.section .text
.global __start
__start:
    ldi r16, 0xFF
    out 0x3D, r16             ; SPL
    ldi r16, 0x08
    out 0x3E, r16             ; SPH
    ldi r16, 103
    sts 0x00C4, r16           ; UBRR0L: 9600 baud @ 16 MHz
    ldi r16, 0x08
    sts 0x00C1, r16           ; UCSR0B: TXEN0
    ldi r16, 0x40
    sts 0x007C, r16           ; ADMUX: REFS0 (AVcc), ADC0
    clr r20
    clr r21
    ldi r22, 0x5A
convert:
    ldi r16, 0xC7
    sts 0x007A, r16           ; ADCSRA: ADEN | ADSC | ADPS2:0
wait:
    ; 16 register-only instructions between polls of ADSC.
    eor r20, r22
    lsl r21
    adc r21, r20
    inc r22
    subi r20, 0xFD
    swap r21
    add r20, r21
    mov r23, r20
    andi r23, 0x0F
    or r21, r23
    com r22
    lsr r20
    sbc r21, r22
    dec r23
    eor r22, r21
    neg r20
    lds r16, 0x007A           ; ADCSRA
    sbrc r16, 6               ; ADSC still set: conversion running
    rjmp wait
    lds r17, 0x0078           ; ADCL (must be read first)
    lds r18, 0x0079           ; ADCH
    lds r16, 0x00C0           ; UCSR0A
    sbrs r16, 5               ; UDRE0
    rjmp convert
    eor r17, r20
    sts 0x00C6, r17           ; UDR0
    rjmp convert
