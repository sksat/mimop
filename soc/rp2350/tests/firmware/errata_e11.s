@ RP2350-E11 (datasheet D.10.1). Writes to PSRAM in QMI window 1 and cleans the whole XIP cache.
@ Reports the flash word at the same offset of window 0, then the PSRAM word, both through the
@ cache, and the PSRAM word without it.

.include "errata.inc"

.equ XIP_CTRL_SET, 0x400CA000
.equ WRITABLE_M1, 1 << 11
.equ FLASH, 0x10000000
.equ PSRAM, 0x11000000
.equ PSRAM_NOCACHE, 0x15000000
.if WORKAROUND
.equ CLEAN, 0x1BFFC001              @ xip_cache_clean_all() of the SDK
.else
.equ CLEAN, 0x18000001
.endif

.thumb_func
start:
    li r0, XIP_CTRL_SET
    movw r1, #WRITABLE_M1
    str r1, [r0]
    li r0, PSRAM
    li r1, 0x11223344
    str r1, [r0]

    li r0, CLEAN
    movs r1, #0
    movs r2, #0
1:  strb r1, [r0, r2]
    adds r2, #8
    cmp r2, #0x4000
    bne 1b

.irp address, FLASH, PSRAM, PSRAM_NOCACHE
    li r0, \address
    ldr r0, [r0]
    report r0
.endr
    finish
.ltorg
