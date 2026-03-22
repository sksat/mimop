; AVR UART hello: send "Hello\n" over USART0
; Target: ATmega328P
; Build: avr-as -mmcu=atmega328p -o uart_hello.o uart_hello.S && avr-ld -o uart_hello.elf uart_hello.o

.org 0x0000
    rjmp start

start:
    ; Enable TX: UCSR0B = (1 << TXEN0) = 0x08
    ldi r16, 0x08
    sts 0x00C1, r16     ; UCSR0B

    ; Send 'H'
    ldi r16, 0x48
    sts 0x00C6, r16     ; UDR0
    ; Send 'e'
    ldi r16, 0x65
    sts 0x00C6, r16
    ; Send 'l'
    ldi r16, 0x6C
    sts 0x00C6, r16
    ; Send 'l'
    ldi r16, 0x6C
    sts 0x00C6, r16
    ; Send 'o'
    ldi r16, 0x6F
    sts 0x00C6, r16
    ; Send '\n'
    ldi r16, 0x0A
    sts 0x00C6, r16

    ; Infinite loop
done:
    rjmp done
