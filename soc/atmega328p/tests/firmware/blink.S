; AVR blink: toggle PB5 (Arduino UNO D13 LED) with delay loop
; Target: ATmega328P
; Build: clang --target=avr -mmcu=atmega328p -nostdlib -o blink.elf blink.S

.section .text
.global __start
__start:
    ; Set PB5 as output: DDRB = (1 << 5) = 0x20
    ldi r16, 0x20
    out 0x04, r16       ; DDRB

loop:
    ; Set PB5 high: PORTB = 0x20
    ldi r16, 0x20
    out 0x05, r16       ; PORTB

    ; Delay (~1000 iterations)
    ldi r18, 0xFF
    ldi r19, 0x04
delay_on:
    dec r18
    brne delay_on
    dec r19
    brne delay_on

    ; Set PB5 low: PORTB = 0x00
    ldi r16, 0x00
    out 0x05, r16       ; PORTB

    ; Delay (~1000 iterations)
    ldi r18, 0xFF
    ldi r19, 0x04
delay_off:
    dec r18
    brne delay_off
    dec r19
    brne delay_off

    rjmp loop
