@ otp_access() of the boot ROM (datasheet §5.4.8.21).

.equ ROM_TABLE_LOOKUP, 0x16
.equ RT_FLAG_FUNC_ARM_SEC, 4
.equ OTP_WRITE, 1 << 16
.equ OTP_ECC, 1 << 17
.equ OTP_RAW_DATA, 0x40134000
.equ OTP_GUARDED_DATA, 0x40138000

@ Program one row. r0 holds the status.
.macro program row, value, flags=0
    li r0, \value
    li r1, \row | OTP_WRITE | \flags
    bl otp_write
.endm

.thumb_func
otp_write:
    push {r0, r1, r4, lr}
    movw r0, #'O' | 'A' << 8
    movs r1, #RT_FLAG_FUNC_ARM_SEC
    movs r4, #ROM_TABLE_LOOKUP
    ldrh r4, [r4]
    blx r4
    mov r4, r0
    mov r0, sp
    ldr r2, [sp, #4]
    tst r2, #OTP_ECC
    ite eq
    moveq r1, #4
    movne r1, #2
    blx r4
    add sp, #8
    pop {r4, pc}
