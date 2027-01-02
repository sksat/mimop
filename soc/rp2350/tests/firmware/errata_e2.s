@ RP2350-E2 (datasheet D.9.2). Holds 32 locks, uses the writable SIO registers at 0x180 and above,
@ then tries to claim each lock again. Reports a bit for each claim that wrongly succeeds.

.include "errata.inc"

.equ SIO, 0xD0000000
.equ SPINLOCK0, SIO + 0x100
.equ SOFT_LOCKS, 0x20008000

@ Claim lock r4. Sets r0 to nonzero on success.
.macro claim
.if WORKAROUND                      @ the software lock of hardware_sync_spin_lock
    li r2, SOFT_LOCKS
    add r2, r4
    ldaexb r0, [r2]
    cbnz r0, 8f
    movs r1, #1
    strexb r0, r1, [r2]
    cmp r0, #0
    bne 8f
    dmb
    movs r0, #1
    b 9f
8:  movs r0, #0
9:
.else
    li r2, SPINLOCK0
    ldr r0, [r2, r4, lsl #2]
.endif
.endm

registers:                          @ DOORBELL, PERI_NONSEC, RISC-V soft IRQ and timer, TMDS
    .hword 0x180, 0x184, 0x188, 0x18C, 0x190, 0x1A0, 0x1A4, 0x1B0, 0x1B4, 0x1B8, 0x1BC
    .hword 0x1C0, 0x1C4, 0

.align 2
.thumb_func
start:
    movs r5, #0
    movs r4, #0
    li r2, SOFT_LOCKS
1:  strb r5, [r2, r4]
    adds r4, #1
    cmp r4, #32
    bne 1b

    movs r4, #0
1:  claim
    cbz r0, 3f
    adds r4, #1
    cmp r4, #32
    bne 1b

    ldr r6, =registers
    li r7, SIO
1:  ldrh r0, [r6], #2
    cbz r0, 2f
    str r5, [r7, r0]
    b 1b

2:  movs r4, #0
1:  claim
    cbz r0, 2f
    movs r0, #1
    lsls r0, r4
    orrs r5, r0
2:  adds r4, #1
    cmp r4, #32
    bne 1b
    report r5
    finish
3:  b .                             @ the first claim of a lock must succeed
.ltorg
