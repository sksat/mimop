; Sends \reg over USART0 once the transmit buffer is free. Uses r23.
.macro uart_send reg
1:  lds r23, 0x00C0             ; UCSR0A
    sbrs r23, 5                 ; UDRE0
    rjmp 1b
    sts 0x00C6, \reg            ; UDR0
.endm
