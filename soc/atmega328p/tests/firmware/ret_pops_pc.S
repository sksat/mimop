; AVR ret_pops_pc: RET pops a manually-PUSHed return address
;
; Replaces `cpu_pbt::branch_sequences::ret_pops_pc`. The original
; proptest poked bytes onto the stack via the mock bus and then
; executed a bare RET, verifying that RET picks up the high byte
; first (from higher address) and the low byte second. Here we
; reproduce the same composition using real PUSH instructions:
;
;   1. SP is set up to 0x08FF via OUT SPL/SPH.
;   2. r16 is set to a sentinel (0xEE) so we can detect the jump.
;   3. The word address of `landing` is PUSHed high-byte first,
;      then low-byte, mirroring RCALL's call-frame layout.
;   4. RET pops PCH then PCL and jumps to `landing`.
;   5. `landing` writes 0xAA into r16 and spins, so the assertion
;      r16 == 0xAA succeeds only if RET correctly redirected PC.
;   6. SP must also be back at 0x08FF (both PUSHed bytes popped).
;
; Composition verified beyond Step 41's RET spec:
;   * PUSH/PUSH then RET (no matching RCALL) — same byte ordering
;     contract the original mock-bus test exercised.
;   * Round-trip of the SP↔io_regs mirror across hand-built frames.

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16          ; SPL
    ldi  r16, 0x08
    out  0x3E, r16          ; SPH

    ; Sentinel value — overwritten only if RET reaches `landing`.
    ldi  r16, 0xEE

    ; Build a return frame pointing at `landing` (word address).
    ; AVR RET pops high byte first from higher address, so we PUSH
    ; high byte first (it ends up at the higher SP slot).
    ldi  r17, pm_hi8(landing)
    push r17
    ldi  r17, pm_lo8(landing)
    push r17

    ret                      ; PC ← landing, SP back to 0x08FF

    ; Safety net: if RET were ever to fall through (it never should),
    ; trap here so a regression manifests as r16 == 0xEE, not 0xAA.
trap:
    rjmp trap

landing:
    ldi  r16, 0xAA           ; success marker

end:
    rjmp end
