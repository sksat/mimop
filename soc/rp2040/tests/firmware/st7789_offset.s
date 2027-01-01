.syntax unified
.cpu cortex-m0plus
.thumb

.section .vectors, "ax"
.align 2
    .word 0x20042000
    .word reset_handler + 1

.section .text
.global reset_handler
reset_handler:
    ldr r0, =0x4000c000
    movs r1, #0
    str r1, [r0]
    ldr r1, =0x40014084
    movs r2, #5
    str r2, [r1]
    str r2, [r1, #8]
    str r2, [r1, #32]
    str r2, [r1, #40]
    movs r2, #1
    str r2, [r1, #16]
    str r2, [r1, #24]

    ldr r4, =0xd0000000
    ldr r1, =0x330000
    str r1, [r4, #0x24]
    ldr r1, =0x300000
    str r1, [r4, #0x14]
    ldr r0, =0x40008048
    movs r1, #1
    lsls r1, #11
    str r1, [r0]
    ldr r5, =0x4003c000
    movs r1, #7
    str r1, [r5]
    movs r1, #2
    str r1, [r5, #16]
    str r1, [r5, #4]

    @ Keep D/C stable until the last serial clock of each byte.
    ldr r6, =stream
    ldr r7, =end
    movs r3, #1
    lsls r3, #16
send:
    ldrb r0, [r6]
    adds r6, #1
    cmp r0, #0
    beq command
    str r3, [r4, #0x14]
    b transfer
command:
    str r3, [r4, #0x18]
transfer:
    ldrb r0, [r6]
    adds r6, #1
    str r0, [r5, #8]
    movs r2, #4
wait_rx:
    ldr r1, [r5, #12]
    tst r1, r2
    beq wait_rx
    ldr r1, [r5, #8]
    cmp r6, r7
    blo send
idle:
    wfi
    b idle
stream:
    .byte 0,0x11, 0,0x29, 0,0x3a, 1,0x55
    .byte 0,0x2a, 1,0, 1,0, 1,0, 1,0
    .byte 0,0x2b, 1,0, 1,52, 1,0, 1,53
    .byte 0,0x2c, 1,0xf8, 1,0, 1,7, 1,0xe0
end:
