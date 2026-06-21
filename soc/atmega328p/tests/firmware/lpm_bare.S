; AVR lpm_bare: bare LPM (no operand) reads flash[Z] into r0 implicitly
;
; Exercises the implicit-R0 destination form of LPM (Step 44). Unlike
; `LPM Rd, Z+` (covered by lpm_table.S), bare LPM has no operand: the
; destination is always r0 and Z is NOT post-incremented. This is a
; focused regression for the implicit-R0 semantics — composition over
; "set Z, execute LPM, observe r0".
;
; The firmware places a known constant byte in a flash table at a
; known address, loads Z with that byte address, and executes the
; bare-form LPM. After execution, r0 must equal the table byte and
; Z must be unchanged (no post-inc).
;
; Final observable state:
;   r0  = 0xAB              ; flash[Z]
;   r30 = lo8(table)        ; Z preserved (no post-inc)
;   r31 = hi8(table)
;   SP  = 0x08FF

.section .text
.global __start
__start:
    ; Initialize SP (top of SRAM 0x08FF)
    ldi  r16, 0xFF
    out  0x3D, r16
    ldi  r16, 0x08
    out  0x3E, r16

    ; Z = byte address of `table` in flash
    ldi  r30, lo8(table)
    ldi  r31, hi8(table)

    ; Bare LPM: r0 <- flash[Z], Z unchanged
    lpm

end:
    rjmp end

table:
    .byte 0xAB
