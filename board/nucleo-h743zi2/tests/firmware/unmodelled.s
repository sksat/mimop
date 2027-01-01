.include "common.inc"
    ldr r0, =0x58026400
    ldr r1, [r0]
    vcp 556
    movs r0, #'L'
    bl putc
    idle
