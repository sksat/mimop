; AVR cp_flags_match_sub: CP sets SREG identically to SUB
;
; Replaces `cpu_pbt::arithmetic_sequences::cp_flags_match_sub`. The
; proptest's random (rd, rr) axis is replaced by four representative
; pairs that together exercise every interesting flag column:
;
;   * (0x10, 0x05) — no borrow
;   * (0x05, 0x10) — borrow (C=1), negative result
;   * (0x80, 0x01) — N→0 transition + V (signed overflow)
;   * (0x00, 0x00) — zero result (Z=1)
;
; CP differs from SUB only in that CP discards the result; both must
; produce the same SREG. The firmware:
;   1. Clears SREG, loads r0=rd_val, r1=rr_val, executes CP r0, r1,
;      and stores the resulting SREG to SRAM.
;   2. Clears SREG, reloads r0/r1 (CP doesn't change r0, but be
;      explicit), executes SUB r0, r1, and stores SREG to SRAM.
;   3. The fixture compares the two SREG bytes for each case.
;
; SRAM layout (base 0x0200):
;   0x0200  case0 cp_sreg
;   0x0201  case0 sub_sreg
;   0x0202  case1 cp_sreg
;   0x0203  case1 sub_sreg
;   0x0204  case2 cp_sreg
;   0x0205  case2 sub_sreg
;   0x0206  case3 cp_sreg
;   0x0207  case3 sub_sreg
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

    ; --- Case 0: (0x10, 0x05) ---
    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x10
    mov  r0, r16
    ldi  r16, 0x05
    mov  r1, r16
    cp   r0, r1
    in   r17, 0x3F
    sts  0x0200, r17

    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x10
    mov  r0, r16
    ldi  r16, 0x05
    mov  r1, r16
    sub  r0, r1
    in   r17, 0x3F
    sts  0x0201, r17

    ; --- Case 1: (0x05, 0x10) ---
    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x05
    mov  r0, r16
    ldi  r16, 0x10
    mov  r1, r16
    cp   r0, r1
    in   r17, 0x3F
    sts  0x0202, r17

    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x05
    mov  r0, r16
    ldi  r16, 0x10
    mov  r1, r16
    sub  r0, r1
    in   r17, 0x3F
    sts  0x0203, r17

    ; --- Case 2: (0x80, 0x01) ---
    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x80
    mov  r0, r16
    ldi  r16, 0x01
    mov  r1, r16
    cp   r0, r1
    in   r17, 0x3F
    sts  0x0204, r17

    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x80
    mov  r0, r16
    ldi  r16, 0x01
    mov  r1, r16
    sub  r0, r1
    in   r17, 0x3F
    sts  0x0205, r17

    ; --- Case 3: (0x00, 0x00) ---
    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x00
    mov  r0, r16
    ldi  r16, 0x00
    mov  r1, r16
    cp   r0, r1
    in   r17, 0x3F
    sts  0x0206, r17

    ldi  r16, 0x00
    out  0x3F, r16
    ldi  r16, 0x00
    mov  r0, r16
    ldi  r16, 0x00
    mov  r1, r16
    sub  r0, r1
    in   r17, 0x3F
    sts  0x0207, r17

end:
    rjmp end
