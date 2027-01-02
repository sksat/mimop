; AVR INT0 + EEPROM persistent counter (Arduino-style attachInterrupt + EEPROM)
; Target: ATmega328P
;
; Behavior:
;   1. On boot, read EEPROM[0x0000] (the persisted counter value) and send it
;      to USART0 as ASCII 16-hex 2 digits + '\n'.
;   2. Configure INT0 (PD2) for falling-edge trigger and enable interrupts.
;   3. Idle in a spin loop. Each falling edge on PD2 fires int0_isr which
;      increments the counter and persists it back to EEPROM[0x0000].
;
; Vector table at 0x0000 (each vector = 2 words = 4 bytes, using JMP):
;   Vector 0 (RESET)     — byte addr 0x00
;   Vector 1 (INT0)      — byte addr 0x04
;   Vectors 2..25        — unused, RETI + NOP padding

#include "uart.inc"

.section .text
.global __start

; ---- Vector table ----
; Vector 0 (RESET) at byte 0x00
    jmp __start
; Vector 1 (INT0) at byte 0x04
    jmp int0_isr
; Vectors 2..25 — unused (24 vectors)
    .rept 24
    reti
    nop
    .endr

; ---- Main code (byte addr 0x68) ----
__start:
    ; Stack pointer: SPH:SPL = 0x08FF (RAMEND for ATmega328P)
    ldi r16, 0x08
    out 0x3E, r16           ; SPH (I/O 0x3E = data 0x5E)
    ldi r16, 0xFF
    out 0x3D, r16           ; SPL (I/O 0x3D = data 0x5D)

    ; Enable USART0 TX: UCSR0B (data 0x00C1) = (1 << TXEN0) = 0x08
    ldi r16, 0x08
    sts 0x00C1, r16

    ; --- Read EEPROM[0x0000] into r24 ---
    ; EEARH = 0
    ldi r16, 0x00
    sts 0x0042, r16
    ; EEARL = 0
    sts 0x0041, r16
    ; EECR = (1 << EERE) = 0x01
    ldi r16, 0x01
    sts 0x003F, r16
    ; EEDR holds the cell value
    lds r24, 0x0040

    ; --- Send r24 as ASCII hex (high nibble, low nibble) + '\n' ---
    mov r17, r24            ; preserve original

    ; High nibble
    mov r16, r24
    swap r16
    andi r16, 0x0F
    rcall hex_to_ascii
    uart_send r16         ; UDR0

    ; Low nibble
    mov r16, r17
    andi r16, 0x0F
    rcall hex_to_ascii
    uart_send r16

    ; Newline
    ldi r16, 0x0A
    uart_send r16

    ; --- Configure INT0 falling edge ---
    ; EICRA (data 0x0069) ISC01:ISC00 = 10 (falling)
    ldi r16, 0x02
    sts 0x0069, r16
    ; EIMSK (data 0x003D) INT0 = bit 0
    ldi r16, 0x01
    sts 0x003D, r16
    ; Clear any latched INTF0 (write 1 to EIFR.INTF0)
    ldi r16, 0x01
    sts 0x003C, r16

    ; Global interrupt enable
    sei

; Main idle loop
main_loop:
    rjmp main_loop

; ---- Convert low nibble of r16 to ASCII hex digit in r16 ----
; r16 in: 0x00..0x0F  →  out: '0'..'9','A'..'F'
hex_to_ascii:
    cpi r16, 10
    brlo .Lhex_digit
    ; 10..15 → 'A'..'F'
    subi r16, -55           ; r16 += 55  ('A' - 10 = 55)
    ret
.Lhex_digit:
    subi r16, -48           ; r16 += 48  ('0')
    ret

; ---- INT0 ISR ----
; Increment EEPROM[0x0000] persistently.
; Saves r16, r24, r25, and SREG; uses canonical avr-libc EEPROM write sequence.
int0_isr:
    push r16
    push r24
    ; Save SREG. SREG lives at data 0x005F (I/O 0x3F). Use LDS for clarity.
    lds r16, 0x005F         ; r16 = SREG
    push r16

    ; --- Read current counter from EEPROM[0x0000] ---
    ldi r16, 0x00
    sts 0x0042, r16         ; EEARH = 0
    sts 0x0041, r16         ; EEARL = 0
    ldi r16, 0x01
    sts 0x003F, r16         ; EECR = (1 << EERE)
    lds r24, 0x0040         ; r24 = EEDR (current value)

    ; Increment
    inc r24

    ; --- Write back to EEPROM[0x0000] (canonical avr-libc sequence) ---
    ; EEARH/EEARL already 0 from the read above, but re-establish for clarity
    ldi r16, 0x00
    sts 0x0042, r16
    sts 0x0041, r16
    ; EEDR = r24
    sts 0x0040, r24
    ; EEMPE = 1 (arm 4-cycle window)
    ldi r16, 0x04
    sts 0x003F, r16
    ; EEPE = 1 (start program/erase) — must be within 4 cycles
    ldi r16, 0x02
    sts 0x003F, r16

    ; Spin until EEPE clears (write complete)
.Lwait_eepe:
    lds r16, 0x003F
    sbrc r16, 1             ; skip next if EEPE (bit 1) is clear
    rjmp .Lwait_eepe

    ; Restore SREG, r24, r16 (in reverse push order)
    pop r16
    sts 0x005F, r16         ; SREG = r16
    pop r24
    pop r16
    reti
