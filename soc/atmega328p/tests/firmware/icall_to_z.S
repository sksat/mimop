; AVR icall_to_z: ICALL pushes return PC then jumps to Z
;
; Replaces `cpu_pbt::branch_sequences::icall_pushes_and_jumps_to_z`.
; The original proptest hand-set PC and Z and asserted (a) PC = Z
; after ICALL, (b) SP decremented by 2, (c) RETI/RET would be able
; to recover the original PC. Here the composition is exercised in
; real firmware:
;
;   1. SP is set to 0x08FF.
;   2. r16 is set to a sentinel (0xEE).
;   3. Z (r30:r31) is loaded with the word address of `subroutine`.
;   4. ICALL is executed; the post-ICALL PC (word addr of the
;      instruction immediately after ICALL, i.e. the LDI at
;      `after_icall`) is pushed and PC ← Z.
;   5. `subroutine` records the pushed return address: it POPs the
;      two stack bytes into r18 (low) and r19 (high) — POP pops
;      the low byte first because PUSH/POP is byte-LIFO and the
;      AVR call frame stores high byte at the higher address.
;      Then it sets r16 = 0xAA and RJMPs to `done`.
;
; What the assertions verify (composition beyond Step 41's ICALL):
;   * r16 == 0xAA → ICALL transferred control to Z.
;   * r19:r18 (the high:low bytes of the pushed return address)
;     equal `pm(after_icall)`, the word address of the instruction
;     that would have run had ICALL been a no-op. This proves the
;     SP-mirrored push wrote the *correct* return address.
;   * SP == 0x08FF − 2 + 2 = 0x08FF after the two POPs (frame
;     balance, since the subroutine never executes RET).

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16          ; SPL
    ldi  r16, 0x08
    out  0x3E, r16          ; SPH

    ; Sentinel
    ldi  r16, 0xEE

    ; Z = word address of `subroutine`
    ldi  r30, pm_lo8(subroutine)
    ldi  r31, pm_hi8(subroutine)

    icall                    ; push PC of next instr, PC ← Z
after_icall:
    ; If ICALL truly returned here we'd want a safe trap; the
    ; subroutine never RETs, so this is only reachable on regression.
    nop
trap:
    rjmp trap

subroutine:
    ; Pop the two return-address bytes off the stack. PUSH wrote
    ; the high byte at the higher SP slot and the low byte at the
    ; lower SP slot (matching AVR's RET pop order); the topmost
    ; byte (at SP+1 before POP) is the low byte, so POP yields:
    ;   r18 ← low(pm(after_icall))
    ;   r19 ← high(pm(after_icall))
    pop  r18
    pop  r19

    ldi  r16, 0xAA           ; success marker

done:
    rjmp done
