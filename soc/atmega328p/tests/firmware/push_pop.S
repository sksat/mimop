; AVR push_pop: subroutine that saves/restores caller registers
;
; Canonical AVR firmware pattern: a subroutine that needs to clobber
; some general-purpose registers PUSHes them on entry and POPs them
; in reverse order before RET, so the caller sees its state intact.
; Exercises PUSH (Step 39), POP (Step 39), RCALL/RET (Steps 40/41),
; and the SP↔io_regs mirror in concert with explicit-stack ops.
;
; The caller sets r16/r17/r18 to known values and calls a
; subroutine that overwrites them to compute a sum into r20, then
; restores them. After return, r16/r17/r18 must equal their
; pre-call values; r20 holds the subroutine's result.
;
; Final state:
;   r16 = 0xAA, r17 = 0xBB, r18 = 0xCC   ; preserved by PUSH/POP
;   r20 = 0x66                            ; 0x11 + 0x22 + 0x33
;   SP  = 0x08FF                          ; fully balanced

.section .text
.global __start
__start:
    ; SP = 0x08FF
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; Caller's working registers
    ldi  r16, 0xAA
    ldi  r17, 0xBB
    ldi  r18, 0xCC

    rcall subroutine

end:
    rjmp end

subroutine:
    ; Save caller's r16/r17/r18 (3 PUSHes, SP -= 3)
    push r16
    push r17
    push r18

    ; Clobber and compute (0x11 + 0x22 + 0x33 = 0x66) into r20
    ldi  r16, 0x11
    ldi  r17, 0x22
    ldi  r18, 0x33
    mov  r20, r16
    add  r20, r17
    add  r20, r18

    ; Restore in reverse order (LIFO, 3 POPs, SP += 3)
    pop  r18
    pop  r17
    pop  r16

    ret
