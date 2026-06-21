; AVR ijmp_to_z: IJMP transfers PC to the word address held in Z
;
; Replaces `cpu_pbt::branch_sequences::ijmp_jumps_to_z`. The original
; proptest loaded Z with a random word address and verified that
; IJMP set PC = Z. Here the composition is re-expressed in real
; firmware:
;
;   1. SP is initialised (defensively — IJMP itself does not touch
;      the stack, but the same firmware must not corrupt SP either).
;   2. r16 is set to a sentinel (0xEE).
;   3. Z (r30:r31) is loaded with the word address of `target`.
;   4. IJMP is executed.
;   5. `target` sets r16 = 0xAA and spins.
;
; If IJMP failed to redirect PC, the `trap` label between IJMP and
; `target` would run and r16 would stay 0xEE.
;
; Composition verified beyond Step 40's IJMP spec:
;   * Z register pair → PC plumbing across the real instruction
;     fetch pipeline (no mock bus).
;   * SP untouched: the `sp == 0x08FF` assertion catches any
;     accidental stack push, which would be a spec regression.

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

    ; Z = word address of `target`
    ldi  r30, pm_lo8(target)
    ldi  r31, pm_hi8(target)

    ijmp                     ; PC ← Z

trap:
    rjmp trap

target:
    ldi  r16, 0xAA

end:
    rjmp end
