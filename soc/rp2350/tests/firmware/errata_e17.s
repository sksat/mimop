@ RP2350-E17 (datasheet D.7.2). A row with ECC and a raw row that is not a valid ECC value.
@ Reports the ECC row through a guarded read, or 0xBAD if the read faults.

.equ OWN_FAULT, 1
.include "errata.inc"
.include "errata_otp.inc"

.equ ECC_ROW, 0x400
.if WORKAROUND
.equ RAW_ROW, 0x402                 @ another pair of rows
.else
.equ RAW_ROW, 0x401
.endif

.thumb_func
fault:
    movw r0, #0xBAD
    report r0
    finish

.thumb_func
start:
    program ECC_ROW, 0x1234, OTP_ECC
    program RAW_ROW, 0x000003
    li r1, OTP_GUARDED_DATA + 2 * ECC_ROW
    ldrh r0, [r1]
    report r0
    finish
