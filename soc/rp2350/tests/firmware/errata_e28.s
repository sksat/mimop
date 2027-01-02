@ RP2350-E28 (datasheet D.7.3). Protects the lock words of page 5 against changes, then restarts
@ because keys and locks take effect at power-up. Reports LOCK_NS of page 5 after an attempt to
@ change it, and the lock word of page 40, which has no protection.

.include "errata.inc"
.include "errata_otp.inc"
.include "errata_reboot.inc"

.equ KEY1, 0xF48
.equ KEY1_VALID, 0xF79
.equ PAGE0_LOCK0, 0xF80
.equ PAGE0_LOCK1, 0xF81
.equ KEY_W_1, 1
.equ KEY_R_1, 1 << 3
.equ NO_KEY_STATE, 1 << 6           @ inaccessible without the key
.equ LOCK_S_READ_ONLY, 1
.equ LOCK_NS_READ_ONLY, 1 << 2
.equ COPIES, 0x010101

.thumb_func
start:
    li r4, WATCHDOG
    ldr r5, [r4, #WATCHDOG_SCRATCH0]
    cmp r5, #0
    bne restarted
    movs r5, #1
    str r5, [r4, #WATCHDOG_SCRATCH0]
.if WORKAROUND                      @ the locks of a page do cover its lock words
    program PAGE0_LOCK1 + 2 * 5, LOCK_S_READ_ONLY * COPIES
.else
    program KEY1, 0x5AA5, OTP_ECC
    program KEY1_VALID, COPIES
    program PAGE0_LOCK0 + 2 * 5, KEY_W_1 * COPIES
    program PAGE0_LOCK0 + 2 * 63, (KEY_R_1 | NO_KEY_STATE) * COPIES
.endif
    arm_watchdog 0x01FFFFFE         @ from OTP on
    b .

restarted:
    program PAGE0_LOCK1 + 2 * 5, (LOCK_S_READ_ONLY | LOCK_NS_READ_ONLY) * COPIES
    li r1, OTP_RAW_DATA + 4 * (PAGE0_LOCK1 + 2 * 5)
    ldr r0, [r1]
    and r0, r0, #LOCK_NS_READ_ONLY
    report r0
    li r1, OTP_RAW_DATA + 4 * (PAGE0_LOCK1 + 2 * 40)
    ldr r0, [r1]
    report r0
    finish
