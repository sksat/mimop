; AVR subi_matches_sub: SUBI K observationally identical to SUB Rd, Rr (Rr=K)
;
; Replaces `cpu_pbt::arithmetic_sequences::subi_matches_sub`. The
; proptest's random (rd, k) axis is replaced by four representative
; pairs that together exercise every interesting flag column:
;
;   * (0x10, 0x05) — no borrow, positive result, all flags clear
;   * (0x05, 0x10) — borrow (C=1), N=1, two's-complement underflow
;   * (0x80, 0x01) — N=1 → N=0 transition + V (signed overflow)
;   * (0x00, 0x00) — zero result (Z=1), no other flags
;
; For each pair we run SUBI on r16 (SUBI is restricted to r16..r31)
; and SUB on r0/r1 (rd=r0, rr=r1) starting from the same operands,
; then store both result bytes and both SREG bytes to SRAM. The
; fixture compares the SUBI and SUB outputs byte-for-byte. The
; cross-instruction equivalence is not a property of either spec
; in isolation.
;
; SRAM layout (base 0x0200):
;   0x0200  case0 subi_result
;   0x0201  case0 sub_result
;   0x0202  case0 subi_sreg
;   0x0203  case0 sub_sreg
;   0x0204..0x0207  case1
;   0x0208..0x020B  case2
;   0x020C..0x020F  case3
;
; SREG is at io address 0x3F (= data-space 0x5F).

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; --- Case 0: (0x10, 0x05) — no borrow ---
    ; Clear SREG so prior carry/etc. don't leak (SUB/SUBI fully
    ; overwrite C/Z/N/V/S/H, so this is belt-and-braces, but it
    ; makes the test independent of init state).
    ldi  r16, 0x00
    out  0x3F, r16

    ldi  r16, 0x10
    subi r16, 0x05
    in   r17, 0x3F        ; capture SREG after SUBI
    sts  0x0200, r16      ; subi_result
    sts  0x0202, r17      ; subi_sreg

    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x10
    mov  r0, r16
    ldi  r16, 0x05
    mov  r1, r16
    sub  r0, r1
    in   r17, 0x3F
    sts  0x0201, r0
    sts  0x0203, r17

    ; --- Case 1: (0x05, 0x10) — borrow ---
    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x05
    subi r16, 0x10
    in   r17, 0x3F
    sts  0x0204, r16
    sts  0x0206, r17

    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x05
    mov  r0, r16
    ldi  r16, 0x10
    mov  r1, r16
    sub  r0, r1
    in   r17, 0x3F
    sts  0x0205, r0
    sts  0x0207, r17

    ; --- Case 2: (0x80, 0x01) — N→0 + V ---
    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x80
    subi r16, 0x01
    in   r17, 0x3F
    sts  0x0208, r16
    sts  0x020A, r17

    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x80
    mov  r0, r16
    ldi  r16, 0x01
    mov  r1, r16
    sub  r0, r1
    in   r17, 0x3F
    sts  0x0209, r0
    sts  0x020B, r17

    ; --- Case 3: (0x00, 0x00) — zero result ---
    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x00
    subi r16, 0x00
    in   r17, 0x3F
    sts  0x020C, r16
    sts  0x020E, r17

    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x00
    mov  r0, r16
    ldi  r16, 0x00
    mov  r1, r16
    sub  r0, r1
    in   r17, 0x3F
    sts  0x020D, r0
    sts  0x020F, r17

end:
    rjmp end
