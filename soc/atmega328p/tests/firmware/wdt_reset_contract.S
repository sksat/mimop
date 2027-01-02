; Fixed SRAM addresses avoid startup code and preserve the marker across reset.
; Report: 'C' on cold boot, then 'R' and 18 raw snapshot bytes on WDT boot.
.equ MCUSR, 0x54
.equ WDTCSR, 0x60
.equ UCSR0B, 0xC1

#include "uart.inc"

.section .text
.global __start
__start:
    ; Snapshot before configuring any I/O register.
    lds r17, MCUSR
    sts 0x0200, r17
    lds r16, 0x24
    sts 0x0201, r16             ; DDRB
    lds r16, 0x25
    sts 0x0202, r16             ; PORTB
    lds r16, 0x2B
    sts 0x0203, r16             ; PORTD
    lds r16, 0x45
    sts 0x0204, r16             ; TCCR0B
    lds r16, 0x6E
    sts 0x0205, r16             ; TIMSK0
    lds r16, 0x81
    sts 0x0206, r16             ; TCCR1B
    lds r16, 0xB1
    sts 0x0207, r16             ; TCCR2B
    lds r16, UCSR0B
    sts 0x0208, r16
    lds r16, 0xC4
    sts 0x0209, r16             ; UBRR0L
    lds r16, 0x4C
    sts 0x020A, r16             ; SPCR
    lds r16, 0x7A
    sts 0x020B, r16             ; ADCSRA
    lds r16, 0x3D
    sts 0x020C, r16             ; EIMSK
    lds r16, 0xBC
    sts 0x020D, r16             ; TWCR
    lds r16, 0x0280
    sts 0x020E, r16
    lds r16, 0x0281
    sts 0x020F, r16
    lds r16, 0x0282
    sts 0x0210, r16
    lds r16, 0x0283
    sts 0x0211, r16

    sbrc r17, 3               ; MCUSR.WDRF
    rjmp watchdog_boot

cold_boot:
    ldi r16, 0xA5
    sts 0x0280, r16
    ldi r16, 0x5A
    sts 0x0281, r16
    ldi r16, 0xC3
    sts 0x0282, r16
    ldi r16, 0x3C
    sts 0x0283, r16

    ldi r16, 0x20
    sts 0x24, r16              ; DDRB
    sts 0x25, r16              ; PORTB
    ldi r16, 0x0C
    sts 0x2B, r16              ; PORTD pull-ups
    ldi r16, 0x01
    sts 0x45, r16              ; Timer0 clock
    sts 0x6E, r16              ; Timer0 overflow interrupt
    sts 0x81, r16              ; Timer1 clock
    sts 0xB1, r16              ; Timer2 clock
    ldi r16, 0x07
    sts 0xC4, r16              ; USART baud divisor
    ldi r16, 0x40
    sts 0x4C, r16              ; SPI enable
    ldi r16, 0x80
    sts 0x7A, r16              ; ADC enable
    ldi r16, 0x03
    sts 0x3D, r16              ; INT0/1 enable
    ldi r16, 0x04
    sts 0xBC, r16              ; TWI enable
    ldi r16, 0x08
    sts UCSR0B, r16            ; USART TX enable
    ldi r16, 'C'
    uart_send r16

    wdr
    ldi r16, 0x18             ; WDCE | WDE timed sequence
    sts WDTCSR, r16
    ldi r16, 0x08
    sts WDTCSR, r16
spin:
    rjmp spin

watchdog_boot:
    ldi r16, 0x08
    sts UCSR0B, r16            ; TXEN only after the full snapshot
    ldi r16, 'R'
    uart_send r16
    ldi r30, 0x00
    ldi r31, 0x02
    ldi r18, 18
report:
    ld r16, Z+
    uart_send r16
    dec r18
    brne report

    ldi r16, 0
    sts MCUSR, r16            ; WDRF must clear before WDE can clear
    wdr
    ldi r16, 0x18
    sts WDTCSR, r16
    ldi r16, 0
    sts WDTCSR, r16
halt:
    rjmp halt
