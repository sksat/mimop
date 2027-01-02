; AVR UART echo test: poll RXC0, read UDR0, write UDR0 (echo back).
; Target: ATmega328P
;
; No interrupts used — pure polling.
; Expects external injection of bytes via push_uart_rx().

#include "uart.inc"

.section .text
.global __start

__start:
    ; Enable TX and RX: UCSR0B = TXEN0 | RXEN0 = (1<<3) | (1<<4) = 0x18
    ldi r16, 0x18
    sts 0x00C1, r16     ; UCSR0B

poll_rxc:
    ; Poll UCSR0A.RXC0 (bit 7)
    lds r16, 0x00C0     ; UCSR0A
    sbrs r16, 7         ; Skip next if RXC0 set
    rjmp poll_rxc       ; Not set, keep polling

    ; RXC0 set: read UDR0
    lds r17, 0x00C6     ; UDR0 → r17

    ; Echo: write received byte back to UDR0
    uart_send r17     ; UDR0 ← r17

    ; Loop back to poll for more
    rjmp poll_rxc
