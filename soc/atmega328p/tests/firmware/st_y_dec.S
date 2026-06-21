; AVR st_y_dec: ST -Y pre-decrement store, read back via LDD Z+0
;
; Replaces `cpu_pbt::pointer_ldst_sequences::st_y_dec`. The original
; proptest randomised the stored byte; this fixture pins a representative
; value (0x3C) and exercises the same composition:
;
;   1. Y is set to base (0x0201), r0 is loaded with the data byte.
;   2. ST -Y pre-decrements Y to 0x0200 and then stores r0 at
;      SRAM[0x0200] (NOT SRAM[0x0201]).
;   3. Z is set to base-1 (0x0200) and LDD Z+0 reads SRAM[0x0200] into r1.
;
; Final observable state:
;   r0  = 0x3C     ; original value
;   r1  = 0x3C     ; read back via LDD Z+0
;   Y   = 0x0200   ; pre-decremented from 0x0201
;   Z   = 0x0200   ; unchanged by LDD
;   SRAM[0x0200] = 0x3C

.section .text
.global __start
__start:
    ; SP = 0x08FF (defensive)
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; Y = 0x0201
    ldi  r28, 0x01       ; YL
    ldi  r29, 0x02       ; YH

    ; r0 = 0x3C (data byte)
    ldi  r16, 0x3C
    mov  r0, r16

    ; ST -Y: Y -> 0x0200, SRAM[0x0200] = r0
    st   -Y, r0

    ; Z = 0x0200
    ldi  r30, 0x00       ; ZL
    ldi  r31, 0x02       ; ZH

    ; LDD Z+0: r1 = SRAM[0x0200]
    ldd  r1, Z+0

end:
    rjmp end
