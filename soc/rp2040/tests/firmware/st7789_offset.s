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
    bl write_byte
    cmp r6, r7
    blo send

    @ Draw three horizontal bands below the clipping test row.
    str r3, [r4, #0x14]
    ldr r6, =bands
band:
    ldrh r7, [r6]
    ldrh r3, [r6, #2]
pixel:
    lsrs r0, r7, #8
    bl write_byte
    uxtb r0, r7
    bl write_byte
    subs r3, #1
    bne pixel
    adds r6, #4
    ldr r0, =bands_end
    cmp r6, r0
    blo band
idle:
    wfi
    b idle

write_byte:
    str r0, [r5, #8]
    movs r2, #4
wait_rx:
    ldr r1, [r5, #12]
    tst r1, r2
    beq wait_rx
    ldr r1, [r5, #8]
    bx lr
.balign 2
bands:
    .hword 0xf800, 240*45, 0x07e0, 240*44, 0x001f, 240*45
bands_end:
stream:
    .byte 0,0x11, 0,0x29, 0,0x3a, 1,0x55
    .byte 0,0x2a, 1,0, 1,0, 1,0, 1,0
    .byte 0,0x2b, 1,0, 1,52, 1,0, 1,53
    .byte 0,0x2c, 1,0xf8, 1,0, 1,7, 1,0xe0
    .byte 0,0x2a, 1,0, 1,0, 1,0, 1,239
    .byte 0,0x2b, 1,0, 1,54, 1,0, 1,187
    .byte 0,0x2c
end:
