; AVR ld_z_inc: ST via STS, then LD Z+ post-increment load
;
; Replaces `cpu_pbt::pointer_ldst_sequences::ld_z_inc`. The original
; proptest randomised the stored byte; this fixture pins a representative
; value (0xA5) and exercises the same composition:
;
;   1. r0 is loaded with the data byte; STS stores r0 at SRAM[0x0200].
;   2. Z is set to base (0x0200), LD Z+ reads the byte into r1 and
;      post-increments Z to 0x0201.
;
; Final observable state:
;   r0  = 0xA5     ; original value
;   r1  = 0xA5     ; loaded via LD Z+
;   Z   = 0x0201   ; post-incremented from 0x0200
;   SRAM[0x0200] = 0xA5

.section .text
.global __start
__start:
    ; SP = 0x08FF (defensive)
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; r0 = 0xA5 (data byte)
    ldi  r16, 0xA5
    mov  r0, r16

    ; STS 0x0200, r0  -> SRAM[0x0200] = 0xA5
    sts  0x0200, r0

    ; Z = 0x0200
    ldi  r30, 0x00       ; ZL
    ldi  r31, 0x02       ; ZH

    ; LD Z+: r1 = SRAM[0x0200], Z -> 0x0201
    ld   r1, Z+

end:
    rjmp end
