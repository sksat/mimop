.include "common.inc"
    ldr r0, =RCC
    movs r1, #1
    str r1, [r0, #0xd4]
    ldr r4, =0x52000040
    ldr r0, =0x507f0aaa    @ RM0433 §14. SWRM, block trigger, incrementing words
    str r0, [r4, #16]
    mov r0, #0x20000       @ DTCM via AHB
    str r0, [r4, #40]
    ldr r1, =0x24000000
    ldr r2, =0x20000000
    mov r3, #1024
    ldr r5, =0x10001
    movs r6, #0
    movs r7, #0x1f
again:
    adds r6, #1
    str r6, [r1, #1020]
    str r7, [r4, #4]
    str r3, [r4, #20]
    str r1, [r4, #24]
    str r2, [r4, #28]
    str r5, [r4, #12]
wait_ctc:
    ldr r0, [r4]
    tst r0, #2
    beq wait_ctc
    b again
