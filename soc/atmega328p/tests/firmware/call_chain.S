; AVR call_chain: exercise RCALL / RET / SP push-pop sequence
;
; Recent Phase S-2 specs (Steps 39-41) cover PUSH/POP, RCALL,
; RET, RETI, IJMP, ICALL at the instruction-spec level. This
; firmware drives the call/return path end-to-end: SP is set up
; via OUT to SPL/SPH, three nested-style subroutine calls
; accumulate values into r20, and RET pops the return PC each
; time. The system layer's cpu.sp ↔ io_regs[SPL/SPH] mirror is
; implicitly verified — without it, RCALL/RET would dereference
; the wrong address.
;
; Final observable state:
;   r20 = 30 (5 + 10 + 15)
;   SP  = 0x08FF (back to top after 3 RCALL/RET pairs)

.section .text
.global __start
__start:
    ; Initialize SP to top of SRAM (0x08FF on ATmega328P)
    ldi  r16, 0xFF
    out  0x3D, r16          ; SPL
    ldi  r16, 0x08
    out  0x3E, r16          ; SPH

    ; r20 = accumulator
    ldi  r20, 0

    rcall add_5             ; r20 += 5  → 5
    rcall add_10            ; r20 += 10 → 15
    rcall add_15            ; r20 += 15 → 30

end:
    rjmp end

add_5:
    ldi  r21, 5
    add  r20, r21
    ret

add_10:
    ldi  r21, 10
    add  r20, r21
    ret

add_15:
    ldi  r21, 15
    add  r20, r21
    ret
