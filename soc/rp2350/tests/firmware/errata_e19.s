@ RP2350-E19 (datasheet D.2.6). The watchdog restarts SIO and the later stages of the PSM while
@ FRCE_OFF keeps one of them off. Reports the number of restarts.

.include "errata.inc"
.include "errata_reboot.inc"

.equ PROC1, 1 << 24
.equ SIO, 1 << 21
.equ STAGES, 0x01FFFFFF & ~(SIO - 1)

.thumb_func
start:
    li r4, WATCHDOG
    ldr r5, [r4, #WATCHDOG_SCRATCH0]
    cbnz r5, restarted
    movs r5, #1
    str r5, [r4, #WATCHDOG_SCRATCH0]
    arm_watchdog STAGES
    li r0, PSM_FRCE_OFF             @ may hold this core too, so the last thing to do
.if WORKAROUND
    li r1, PROC1                    @ the only stage that may stay off
.else
    li r1, SIO
.endif
    str r1, [r0]
    b .

restarted:
    report r5
    finish
