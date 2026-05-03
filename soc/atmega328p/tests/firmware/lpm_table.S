; AVR lpm_table: read a 4-byte constant table from flash via LPM Z+
;
; Exercises LPM Rd, Z+ (Step 44) in a loop, accumulating a sum into
; r20 with DEC + BRNE control flow. Real firmware that demonstrates
; the program-memory read path the spec verifies in isolation.
;
; Final observable state:
;   r20 = 0xA0   ; 0x10 + 0x20 + 0x30 + 0x40
;   r24 = 0      ; loop counter exhausted
;   Z   = table_addr + 4 (post-incremented 4 times)

.section .text
.global __start
__start:
    ; Initialize SP (top of SRAM 0x08FF)
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; Z = byte address of `table` in flash
    ldi  r30, lo8(table)
    ldi  r31, hi8(table)

    ; r20 = accumulator, r24 = loop counter
    ldi  r20, 0
    ldi  r24, 4

loop:
    lpm  r1, Z+              ; r1 = flash[Z], Z post-incremented
    add  r20, r1
    dec  r24
    brne loop                ; continue while r24 != 0

end:
    rjmp end

table:
    .byte 0x10, 0x20, 0x30, 0x40
