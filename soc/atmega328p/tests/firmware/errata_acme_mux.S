; ATMEGA328P-ACME-MUX (DS80000855). Compares AIN0 with ADC2 after the multiplexer was on the
; 1.1 V reference, and converts ADC2 in this state. Reports ACO, ADCL and ADCH.
; The workaround clears MUX3 before ACME is set.

#include "errata.inc"

#define ACSR 0x30
#define ADCL 0x78
#define ADCH 0x79
#define ADCSRA 0x7A
#define ADCSRB 0x7B
#define ADMUX 0x7C

main:
    ldi r16, 0x4E               ; AVCC as reference, 1.1 V input
    sts ADMUX, r16
    ldi r16, 0x42               ; ADC2
#if WORKAROUND
    sts ADMUX, r16
#endif
    ldi r17, 0x40               ; ACME
    sts ADCSRB, r17
#if !WORKAROUND
    sts ADMUX, r16
#endif
    ldi r16, 32                 ; start-up and propagation delay of the comparator
1:  dec r16
    brne 1b
    in r16, ACSR
    bst r16, 5                  ; ACO
    clr r16
    bld r16, 0
    report r16

    ldi r16, 0xC7               ; ADEN, ADSC, clk / 128
    sts ADCSRA, r16
1:  lds r16, ADCSRA
    sbrc r16, 6
    rjmp 1b
    lds r16, ADCL
    lds r17, ADCH
    report r16
    report r17
    finish 3
