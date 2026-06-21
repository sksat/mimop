; AVR bset_bclr_roundtrip: BSET / BCLR sweep over every SREG bit.
;
; Replaces `cpu_pbt::bit_ops_sequences::bset_bclr_roundtrip`. The proptest
; iterated `bit in 0..8`; the composition under test is that BSET/BCLR
; touch *only* the chosen SREG bit and that a paired BSET then BCLR is a
; round-trip to the original SREG.
;
; What single-instruction Layer 1 specs cover individually:
;   - BSET s: SREG[s] ← 1
;   - BCLR s: SREG[s] ← 0
;
; What this firmware verifies that they don't, in isolation:
;   - Running BSET 0..7 in order produces the *monotonic* SREG progression
;     0x01, 0x03, 0x07, 0x0F, 0x1F, 0x3F, 0x7F, 0xFF — i.e. each BSET sets
;     exactly its own bit and leaves the others alone, across all 8 bits.
;   - Running BCLR 0..7 in order from 0xFF mirrors that monotonically
;     down to 0x00 — i.e. each BCLR clears exactly its own bit.
;   - The two phases compose into an identity (SREG starts at 0, ends 0).
;
; We snapshot SREG into r10..r17 between successive BSETs and into
; r20..r27 between successive BCLRs by reading I/O 0x3F (SREG) with `in`.
; That gives the fixture 16 deterministic checkpoints plus the final
; SREG == 0 assertion, covering the full sweep in one firmware.

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; --- BSET phase: SREG climbs 0x00 → 0xFF, snapshot after each step ---
    bset 0
    in   r10, 0x3F    ; expect 0x01
    bset 1
    in   r11, 0x3F    ; expect 0x03
    bset 2
    in   r12, 0x3F    ; expect 0x07
    bset 3
    in   r13, 0x3F    ; expect 0x0F
    bset 4
    in   r14, 0x3F    ; expect 0x1F
    bset 5
    in   r15, 0x3F    ; expect 0x3F
    bset 6
    in   r16, 0x3F    ; expect 0x7F
    bset 7
    in   r17, 0x3F    ; expect 0xFF

    ; --- BCLR phase: SREG falls 0xFF → 0x00, snapshot after each step ---
    bclr 0
    in   r20, 0x3F    ; expect 0xFE
    bclr 1
    in   r21, 0x3F    ; expect 0xFC
    bclr 2
    in   r22, 0x3F    ; expect 0xF8
    bclr 3
    in   r23, 0x3F    ; expect 0xF0
    bclr 4
    in   r24, 0x3F    ; expect 0xE0
    bclr 5
    in   r25, 0x3F    ; expect 0xC0
    bclr 6
    in   r26, 0x3F    ; expect 0x80
    bclr 7
    in   r27, 0x3F    ; expect 0x00

end:
    rjmp end
