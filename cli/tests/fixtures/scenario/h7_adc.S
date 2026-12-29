.syntax unified
.thumb
.word 0x20010000, reset
.thumb_func
reset:
    ldr r0, =0x58024400
    mov r1, #32
    str r1, [r0, #0xd8]
    mov r1, #0x1000000
    str r1, [r0, #0xe0]
    ldr r0, =0x40022000
    mov r1, #15
    bl sample
    mov r4, r2
    ldr r0, =0x58026000
    mov r1, #2
    bl sample
    mov r5, r2
1:  b 1b

// Single conversion with synchronous kernel clock, polling LDORDY, ADRDY and EOC.
.thumb_func
sample:
    mov r2, #65536
    str r2, [r0, #0x308]
    ldr r3, =0x10000300
    str r3, [r0, #8]
1:  ldr r2, [r0]
    tst r2, #4096
    beq 1b
    mov r2, #1
    lsl r2, r1
    str r2, [r0, #28]
    lsl r2, r1, #6
    str r2, [r0, #48]
    orr r3, #1
    str r3, [r0, #8]
2:  ldr r2, [r0]
    tst r2, #1
    beq 2b
    orr r3, #4
    str r3, [r0, #8]
3:  ldr r2, [r0]
    tst r2, #4
    beq 3b
    ldrh r2, [r0, #64]
    bx lr
