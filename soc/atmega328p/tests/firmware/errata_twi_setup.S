; ATMEGA328P-TWI-SETUP (DS80000855). TWI slave transmitter at address 0x32 that sends 1, 2, 3.
; The workaround is a delay between TWDR and TWCR.

#include "errata.inc"

#define TWSR 0xB9
#define TWAR 0xBA
#define TWDR 0xBB
#define TWCR 0xBC
#define ACK 0xC4                ; TWINT, TWEA, TWEN

main:
    ldi r16, 0x32 << 1
    sts TWAR, r16
    ldi r17, ACK
    sts TWCR, r17
    ldi r18, 1
1:  lds r16, TWCR
    sbrs r16, 7
    rjmp 1b
    lds r16, TWSR
    andi r16, 0xF8
    cpi r16, 0xA8               ; address received, ACK returned
    breq send
    cpi r16, 0xB8               ; byte sent, ACK received
    breq send
    sts TWCR, r17
    rjmp 1b
send:
    sts TWDR, r18
#if WORKAROUND
    nop
    nop
    nop
    nop
#endif
    sts TWCR, r17
    inc r18
    rjmp 1b
