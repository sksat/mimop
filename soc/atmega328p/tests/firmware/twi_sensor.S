; AVR TWI (I2C) master sensor read → UART hex dump.
; Target: ATmega328P
;
; Acts as I2C master to a slave at 7-bit address 0x68 (e.g. DS3231 RTC,
; MPU-6050). Selects register 0x00 with a write transaction, then reads
; 2 bytes back via repeated-START + SLA+R, and finally sends the two
; bytes as 4 ASCII hex characters + newline over USART0 TX.
;
; Sequence:
;   1. Enable USART0 TX, TWBR, TWEN
;   2. Write transaction: START → SLA+W (0xD0) → reg 0x00 → STOP
;   3. Read transaction:  START → SLA+R (0xD1) → byte+ACK (r24)
;                                          → byte+NACK (r25) → STOP
;   4. Send hex(r24) hex(r25) '\n'  via USART0
;   5. Spin.
;
; Register cheatsheet (data-memory addresses):
;   USART0:  UCSR0B=0xC1, UDR0=0xC6
;   TWI:     TWBR=0xB8, TWSR=0xB9, TWDR=0xBB, TWCR=0xBC
;
; TWCR bits: TWINT=7, TWEA=6, TWSTA=5, TWSTO=4, TWEN=2
;   TWINT|TWSTA|TWEN              = 0xA4   (START)
;   TWINT|TWEN                    = 0x84   (send/recv with NACK)
;   TWINT|TWEA|TWEN               = 0xC4   (recv with ACK)
;   TWINT|TWSTO|TWEN              = 0x94   (STOP)

.section .text
.global __start

__start:
    ; --- Stack pointer: RAMEND = 0x08FF on ATmega328P ---
    ldi r16, 0xFF
    out 0x3D, r16               ; SPL
    ldi r16, 0x08
    out 0x3E, r16               ; SPH

    ; --- USART0: enable TX (UCSR0B = 1<<TXEN0 = 0x08) ---
    ldi r16, 0x08
    sts 0x00C1, r16             ; UCSR0B

    ; --- TWI bit-rate (any value — emu uses fixed action_cycles) ---
    ldi r16, 32
    sts 0x00B8, r16             ; TWBR

    ; --- Enable TWI (TWCR = 1<<TWEN) ---
    ldi r16, 0x04
    sts 0x00BC, r16             ; TWCR

    ; =====================================================================
    ; Write transaction: START → SLA+W (0xD0) → register pointer 0x00 → STOP
    ; =====================================================================

    ; --- START ---
    ldi r16, 0xA4               ; TWINT|TWSTA|TWEN
    sts 0x00BC, r16             ; TWCR
wait_start_w:
    lds r16, 0x00BC             ; TWCR
    sbrs r16, 7                 ; skip if TWINT set
    rjmp wait_start_w

    ; --- Send SLA+W = 0x68<<1 | 0 = 0xD0 ---
    ldi r16, 0xD0
    sts 0x00BB, r16             ; TWDR
    ldi r16, 0x84               ; TWINT|TWEN (clear TWINT, transmit)
    sts 0x00BC, r16             ; TWCR
wait_slaw:
    lds r16, 0x00BC
    sbrs r16, 7
    rjmp wait_slaw

    ; --- Send register pointer 0x00 ---
    ldi r16, 0x00
    sts 0x00BB, r16             ; TWDR
    ldi r16, 0x84               ; TWINT|TWEN
    sts 0x00BC, r16
wait_regaddr:
    lds r16, 0x00BC
    sbrs r16, 7
    rjmp wait_regaddr

    ; --- STOP (releases bus; TWINT is NOT set after STOP) ---
    ldi r16, 0x94               ; TWINT|TWSTO|TWEN
    sts 0x00BC, r16

    ; =====================================================================
    ; Read transaction: START → SLA+R (0xD1) → 2 bytes → STOP
    ; =====================================================================

    ; --- START ---
    ldi r16, 0xA4
    sts 0x00BC, r16
wait_start_r:
    lds r16, 0x00BC
    sbrs r16, 7
    rjmp wait_start_r

    ; --- Send SLA+R = (0x68<<1) | 1 = 0xD1 ---
    ldi r16, 0xD1
    sts 0x00BB, r16             ; TWDR
    ldi r16, 0x84               ; TWINT|TWEN
    sts 0x00BC, r16
wait_slar:
    lds r16, 0x00BC
    sbrs r16, 7
    rjmp wait_slar

    ; --- Receive byte 1 with ACK (want more) ---
    ldi r16, 0xC4               ; TWINT|TWEA|TWEN
    sts 0x00BC, r16
wait_byte1:
    lds r16, 0x00BC
    sbrs r16, 7
    rjmp wait_byte1
    lds r24, 0x00BB             ; TWDR → r24

    ; --- Receive byte 2 with NACK (last byte) ---
    ldi r16, 0x84               ; TWINT|TWEN
    sts 0x00BC, r16
wait_byte2:
    lds r16, 0x00BC
    sbrs r16, 7
    rjmp wait_byte2
    lds r25, 0x00BB             ; TWDR → r25

    ; --- STOP ---
    ldi r16, 0x94               ; TWINT|TWSTO|TWEN
    sts 0x00BC, r16

    ; =====================================================================
    ; Emit hex(r24) hex(r25) '\n'  over USART0
    ; =====================================================================

    ; r24 high nibble
    mov r18, r24
    swap r18                    ; high → low nibble
    andi r18, 0x0F
    rcall to_hex
    sts 0x00C6, r18             ; UDR0

    ; r24 low nibble
    mov r18, r24
    andi r18, 0x0F
    rcall to_hex
    sts 0x00C6, r18

    ; r25 high nibble
    mov r18, r25
    swap r18
    andi r18, 0x0F
    rcall to_hex
    sts 0x00C6, r18

    ; r25 low nibble
    mov r18, r25
    andi r18, 0x0F
    rcall to_hex
    sts 0x00C6, r18

    ; newline
    ldi r18, 0x0A
    sts 0x00C6, r18

done:
    rjmp done

; --- to_hex: convert nibble in r18 (0..15) to ASCII in r18 ---
;     0..9   → '0'..'9'
;     10..15 → 'A'..'F'
to_hex:
    cpi r18, 10
    brlo to_hex_digit
    subi r18, -7                ; +7 to skip ':;<=>?@' between '9' and 'A'
to_hex_digit:
    subi r18, -0x30             ; +0x30 ('0')
    ret
