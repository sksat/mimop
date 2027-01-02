@ Restart through the watchdog with the PSM stages of \stages. SCRATCH0 survives it.

.equ PSM_FRCE_OFF, 0x40018004
.equ PSM_WDSEL, 0x40018008
.equ WATCHDOG, 0x400D8000
.equ WATCHDOG_LOAD, 0x04
.equ WATCHDOG_SCRATCH0, 0x0C
.equ WATCHDOG_ENABLE, 1 << 30
.equ TICKS_WATCHDOG, 0x40108030

.macro arm_watchdog stages
    li r0, PSM_WDSEL
    li r1, \stages
    str r1, [r0]
    li r0, TICKS_WATCHDOG
    movs r1, #1
    str r1, [r0, #4]                @ CYCLES
    str r1, [r0]                    @ ENABLE
    li r0, WATCHDOG
    movw r1, #200
    str r1, [r0, #WATCHDOG_LOAD]
    li r1, WATCHDOG_ENABLE
    str r1, [r0]
.endm
