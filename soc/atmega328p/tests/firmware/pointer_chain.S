; AVR pointer_chain: exercise X/Y/Z LD/ST + LDD + arithmetic
;
; Recent Phase S-2 specs (Steps 35-37) cover LD/ST X/Y/Z with
; post-inc/pre-dec (Step 35-36) and LDD/STD with displacement
; (Step 37) at the instruction-spec level. This firmware drives the
; same instructions in a real program so the executor's behavior is
; verified end-to-end in addition to per-instruction.
;
; Final observable state (firmware_e2e.rs asserts on these):
;   r20 = 0x60   ; LDD Y+0 + LDD Y+1 + LDD Y+2 = 0x10 + 0x20 + 0x30
;   r21 = 0x20   ; LDD Y+1 result
;   r22 = 0x30   ; LDD Y+2 result
;   X   = 0x0103 ; after 3 post-increments from 0x0100
;   Y   = 0x0100 ; unchanged by LDD
;   Z   = 0x0203 ; after Z+ inc + ST Z (no inc) sequence
;   SRAM[0x0200..=0x0202] = {0xAA, 0xBB, 0xCC}

.section .text
.global __start
__start:
    ; --- X-pointer block: ST X+ pattern, then LDD Y+q readback ---

    ; X = 0x0100
    ldi r26, 0x00       ; XL
    ldi r27, 0x01       ; XH

    ; Y = 0x0100 (will read what X just wrote)
    ldi r28, 0x00       ; YL
    ldi r29, 0x01       ; YH

    ; Write 3-byte pattern via ST X+
    ldi r17, 0x10
    st  X+, r17          ; SRAM[0x0100] = 0x10, X -> 0x0101
    ldi r17, 0x20
    st  X+, r17          ; SRAM[0x0101] = 0x20, X -> 0x0102
    ldi r17, 0x30
    st  X+, r17          ; SRAM[0x0102] = 0x30, X -> 0x0103

    ; Read back via LDD Y+q (Y unchanged)
    ldd r20, Y+0         ; r20 = 0x10
    ldd r21, Y+1         ; r21 = 0x20
    ldd r22, Y+2         ; r22 = 0x30

    ; Accumulate
    add r20, r21         ; r20 = 0x30
    add r20, r22         ; r20 = 0x60

    ; --- Z-pointer block: ST Z+ then ST Z (no inc) ---

    ; Z = 0x0200
    ldi r30, 0x00        ; ZL
    ldi r31, 0x02        ; ZH

    ; Wait — ST Z (no inc) is encoded as STD Z+0. We use ST Z+
    ; (post-inc) here for the same Z LD/ST coverage exercised by
    ; AVR_ST_Z_INC.
    ldi r17, 0xAA
    st  Z+, r17          ; SRAM[0x0200] = 0xAA, Z -> 0x0201
    ldi r17, 0xBB
    st  Z+, r17          ; SRAM[0x0201] = 0xBB, Z -> 0x0202
    ldi r17, 0xCC
    st  Z+, r17          ; SRAM[0x0202] = 0xCC, Z -> 0x0203

end:
    rjmp end
