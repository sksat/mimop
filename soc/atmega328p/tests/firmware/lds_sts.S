; AVR lds_sts: 32-bit absolute-address load/store round-trip
;
; Exercises Step 38's `STS k, Rr` and `LDS Rd, k` — 2-word
; instructions whose second word holds a 16-bit absolute data
; address. Different code path from pointer LD/ST (Step 35-37):
; no X/Y/Z setup, no encoded register-pair, just immediate
; addressing into SRAM.
;
; Final state:
;   r20 = 0xDE, r21 = 0xAD       ; LDS read-back of the stored values
;   SRAM[0x0150] = 0xDE
;   SRAM[0x0151] = 0xAD

.section .text
.global __start
__start:
    ; Store 0xDE at SRAM[0x0150] via STS
    ldi  r16, 0xDE
    sts  0x0150, r16

    ; Store 0xAD at SRAM[0x0151] via STS
    ldi  r16, 0xAD
    sts  0x0151, r16

    ; Read both back via LDS
    lds  r20, 0x0150
    lds  r21, 0x0151

end:
    rjmp end
