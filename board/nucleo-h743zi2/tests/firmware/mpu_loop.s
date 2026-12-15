.include "common.inc"
    @ PM0253 §4.6. RBAR.VALID selects the region for each RASR.
    ldr r0, =0xe000ed90
    movs r1, #16
    str r1, [r0, #12]
    ldr r1, =0x1000873f    @ 4 GiB, SRD=0x87, no access, XN
    str r1, [r0, #16]
    ldr r1, =0x08000011
    str r1, [r0, #12]
    ldr r1, =0x06000029    @ 2 MiB flash, RO executable
    str r1, [r0, #16]
    ldr r1, =0x20000012
    str r1, [r0, #12]
    ldr r1, =0x13000035    @ 128 MiB covering DTCM and AXI SRAM, RW XN
    str r1, [r0, #16]
    movs r1, #5
    str r1, [r0, #4]
    dsb
    isb
.include "mem_loop.inc"
