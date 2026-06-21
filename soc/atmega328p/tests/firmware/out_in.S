; AVR out_in: I/O register round-trip via OUT/IN
;
; Exercises Step 38's `OUT a, Rr` and `IN Rd, a` — 1-word
; instructions for the lower I/O space (addresses 0..63). The
; firmware writes known values to two I/O registers via OUT,
; then reads them back via IN, exercising both the OUT→IN
; round-trip and the IN-after-OUT ordering on the bus fabric.
;
; Round-trip target: PORTB (I/O 0x05). Reading PORTB returns
; the output latch (not pin levels), so OUT then IN must yield
; the value just written.
;
; To also cross the lower-I/O / extended-I/O boundary in a
; second pair, we use DDRB (I/O 0x04) — same property: OUT
; writes the data direction register, IN reads it back.
;
; Final state:
;   r20 = 0x5A   ; IN PORTB read-back of 0x5A
;   r21 = 0xA5   ; IN DDRB  read-back of 0xA5
;   r22 = 0x5A   ; IN PORTB second read confirms latching

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; OUT PORTB, 0x5A
    ldi  r16, 0x5A
    out  0x05, r16

    ; OUT DDRB, 0xA5
    ldi  r17, 0xA5
    out  0x04, r17

    ; IN r20, PORTB  -> should read 0x5A back
    in   r20, 0x05

    ; IN r21, DDRB   -> should read 0xA5 back
    in   r21, 0x04

    ; IN r22, PORTB  -> still 0x5A (latch unaffected by IN)
    in   r22, 0x05

end:
    rjmp end
