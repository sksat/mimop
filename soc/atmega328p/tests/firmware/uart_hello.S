; AVR UART hello: send "Hello\n" over USART0
; Target: ATmega328P
; Build: clang --target=avr -mmcu=atmega328p -nostdlib -o uart_hello.elf uart_hello.S

#include "uart.inc"

.section .text
.global __start
__start:
    ; Enable TX: UCSR0B = (1 << TXEN0) = 0x08
    ldi r16, 0x08
    sts 0x00C1, r16     ; UCSR0B

    ; Send 'H'
    ldi r16, 0x48
    uart_send r16     ; UDR0
    ; Send 'e'
    ldi r16, 0x65
    uart_send r16
    ; Send 'l'
    ldi r16, 0x6C
    uart_send r16
    ; Send 'l'
    ldi r16, 0x6C
    uart_send r16
    ; Send 'o'
    ldi r16, 0x6F
    uart_send r16
    ; Send '\n'
    ldi r16, 0x0A
    uart_send r16

    ; Infinite loop
done:
    rjmp done
