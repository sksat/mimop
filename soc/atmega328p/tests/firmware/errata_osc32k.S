; ATMEGA328P-OSC32K (DS80000855). Measures 128 periods of a 32.768 kHz clock at TOSC1 with Timer1.
; Reports the time in units of 0.5 us, low byte first. Microchip has no workaround for the crystal
; oscillator. WORKAROUND takes the clock from an external oscillator, which does not use it.

#include "errata.inc"

#define TIFR2 0x17
#define TCCR1B 0x81
#define TCNT1L 0x84
#define TCNT1H 0x85
#define TCCR2A 0xB0
#define TCCR2B 0xB1
#define OCR2A 0xB3
#define ASSR 0xB6

main:
#if WORKAROUND
    ldi r16, 0x40               ; EXCLK before AS2 (DS40002061B 18.11.8)
    sts ASSR, r16
    ldi r16, 0x60
#else
    ldi r16, 0x20               ; AS2
#endif
    sts ASSR, r16
    ldi r16, 0x02               ; CTC
    sts TCCR2A, r16
    ldi r16, 127
    sts OCR2A, r16
    ldi r16, 0x01
    sts TCCR2B, r16
1:  lds r16, ASSR               ; until the registers are in the other clock domain
    andi r16, 0x1F
    brne 1b

    rcall match
    ldi r16, 0x02               ; clk / 8
    sts TCCR1B, r16
    rcall match
    lds r16, TCNT1L
    lds r17, TCNT1H
    report r16
    report r17
    finish 2

match:
    ldi r16, 0x02               ; OCF2A
    out TIFR2, r16
1:  sbis TIFR2, 1
    rjmp 1b
    ret
