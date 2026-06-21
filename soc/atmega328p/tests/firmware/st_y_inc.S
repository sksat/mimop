; AVR st_y_inc: ST Y+ post-increment store, read back via LDD Z+0
;
; Replaces `cpu_pbt::pointer_ldst_sequences::st_y_inc`. The original
; proptest randomised the stored byte; this fixture pins a representative
; value (0x5A) and exercises the same composition:
;
;   1. Y is set to base (0x0200), r0 is loaded with the data byte.
;   2. ST Y+ stores r0 at SRAM[0x0200] and post-increments Y to 0x0201.
;   3. Z is set to base (0x0200) and LDD Z+0 reads SRAM[0x0200] into r1.
;
; Final observable state:
;   r0  = 0x5A     ; original value (unchanged by ST Y+)
;   r1  = 0x5A     ; read back via LDD Z+0
;   Y   = 0x0201   ; post-incremented from 0x0200
;   Z   = 0x0200   ; unchanged by LDD
;   SRAM[0x0200] = 0x5A

.section .text
.global __start
__start:
    ; SP = 0x08FF (defensive, no stack used but matches convention)
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; Y = 0x0200
    ldi  r28, 0x00       ; YL
    ldi  r29, 0x02       ; YH

    ; r0 = 0x5A (data byte)
    ldi  r16, 0x5A
    mov  r0, r16

    ; ST Y+: SRAM[0x0200] = r0, Y -> 0x0201
    st   Y+, r0

    ; Z = 0x0200 (read back from original Y base)
    ldi  r30, 0x00       ; ZL
    ldi  r31, 0x02       ; ZH

    ; LDD Z+0: r1 = SRAM[0x0200]
    ldd  r1, Z+0

end:
    rjmp end
