.include "common.inc"
.ifndef latency
.equ latency, 4
.endif
start
    write RCC+0x58, 0x10000000
    write PWR, 0x200
    write 0x40022000, latency
    @ RM0351 RCC_PLLCFGR: MSI 4 MHz * 40 / 2.
    write RCC+12, 0x01002801
    write RCC, 0x01000069
ready:
    ldr r1, [r0]
    tst r1, #0x02000000
    beq ready
    write RCC+8, 3
switch:
    ldr r1, [r0]
    and r1, #12
    cmp r1, #12
    bne switch
    vcp 694
    send '8'
    send '0'
    idle
