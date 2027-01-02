; AVR WDT system-reset + recovery test.
; Target: ATmega328P
;
; On boot, the firmware:
;   1. Initializes SP to RAMEND (0x08FF) and enables USART0 TX.
;   2. Reads MCUSR and checks WDRF (bit 3).
;        - WDRF=0 (cold start)            → send "BOOT\n"
;        - WDRF=1 (returned from WDT reset)→ send "WDT REBOOT\n"
;   3. **Clears MCUSR.WDRF and disables WDT via the timed sequence.**
;      This is the canonical safe recovery pattern: after a WDT reset the
;      hardware leaves `WDE` forced on, so unless firmware clears WDRF and
;      then runs the WDCE/WDE timed write to clear WDE, the dog will bite
;      again and the chip will reset-loop forever.
;   4. **Re-arms WDT in system-reset mode (shortest prescaler)** so the next
;      timeout will reset the CPU again — proving the recovery path works
;      repeatedly: BOOT → WDT REBOOT → WDT REBOOT → ...
;   5. Spins without feeding the dog so the WDT eventually times out and
;      resets the CPU.
;
; The emulator side shortens the WDT timeout via
; `sys.wdt.set_timeout_cycles()` so the test completes quickly.

.equ MCUSR,  0x54
.equ WDTCSR, 0x60
.equ UCSR0B, 0xC1
.equ SPL,    0x5D
.equ SPH,    0x5E

.equ WDRF,   3
.equ WDCE,   4
.equ WDE,    3

#include "uart.inc"

.section .text
.global __start
__start:
    ; --- Initialize SP to RAMEND (0x08FF) ---
    ldi r16, 0xFF
    out 0x3D, r16            ; SPL (I/O port 0x3D = data 0x5D)
    ldi r16, 0x08
    out 0x3E, r16            ; SPH (I/O port 0x3E = data 0x5E)

    ; --- Snapshot MCUSR into r17, then clear it ---
    lds r17, MCUSR           ; r17 = previous reset cause flags
    ; Clear all MCUSR bits: write 0 (MCUSR &= value & 0x0F).
    ldi r16, 0x00
    sts MCUSR, r16

    ; --- Disable WDT via timed sequence (WDCE|WDE then 0) ---
    ; WDR first to give the next timeout the full period budget once we
    ; eventually re-arm. Harmless if WDT is currently disabled.
    wdr
    ldi r16, (1<<WDCE) | (1<<WDE)
    sts WDTCSR, r16          ; open the 4-cycle timed window
    ldi r16, 0x00
    sts WDTCSR, r16          ; commit WDE=0, WDIE=0, WDP=0 → WDT disabled

    ; --- Enable USART0 TX ---
    ldi r16, 0x08            ; TXEN0
    sts UCSR0B, r16

    ; --- Branch on WDRF (bit 3 of r17) ---
    sbrc r17, WDRF
    rjmp send_wdt_reboot

    ; -- Cold start path: send "BOOT\n" --
    ldi r16, 'B'
    uart_send r16
    ldi r16, 'O'
    uart_send r16
    ldi r16, 'O'
    uart_send r16
    ldi r16, 'T'
    uart_send r16
    ldi r16, '\n'
    uart_send r16
    rjmp arm_wdt

send_wdt_reboot:
    ; -- Recovery path: send "WDT REBOOT\n" --
    ldi r16, 'W'
    uart_send r16
    ldi r16, 'D'
    uart_send r16
    ldi r16, 'T'
    uart_send r16
    ldi r16, ' '
    uart_send r16
    ldi r16, 'R'
    uart_send r16
    ldi r16, 'E'
    uart_send r16
    ldi r16, 'B'
    uart_send r16
    ldi r16, 'O'
    uart_send r16
    ldi r16, 'O'
    uart_send r16
    ldi r16, 'T'
    uart_send r16
    ldi r16, '\n'
    uart_send r16

arm_wdt:
    ; --- Arm WDT in system-reset mode with the shortest prescaler ---
    ; Timed sequence: open the WDCE window, then write WDE with WDP=0.
    wdr
    ldi r16, (1<<WDCE) | (1<<WDE)
    sts WDTCSR, r16
    ldi r16, (1<<WDE)        ; WDE=1, WDIE=0, WDP=0
    sts WDTCSR, r16

    ; --- Spin without feeding the dog. WDT will time out and reset CPU. ---
spin:
    rjmp spin
