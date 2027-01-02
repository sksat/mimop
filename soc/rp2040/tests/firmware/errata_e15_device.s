@ RP2040-E15 (datasheet B.5.5), USB device. Sends packets on endpoint 1 IN that become ready
@ near the end of a frame. errata_usb_reader.s is the host. errata_e2e.rs acts as the VL805 hub,
@ which corrupts the acknowledgement in the last 200 us of a frame.

.include "errata.inc"
.include "errata_usb.inc"

.equ DEV_SOF, 1 << 17

@ Wait for the start of a frame.
.macro wait_frame
    peek SOF_RD
    ldr r1, =INTR
    ldr r2, =DEV_SOF
1:  ldr r0, [r1]
    tst r0, r2
    beq 1b
.endm

.thumb_func
start:
    bl usb_device_start
    bl usb_device_connect
    movs r5, #1
next:
    wait_frame
    delay_us 850
    ldr r0, =DATA
    str r5, [r0]
.if WORKAROUND                      @ as dcd_rp2040.c of TinyUSB
    wait_frame
.endif
    subs r0, r5, #1
    lsls r0, #31
    lsrs r0, #31 - 13               @ DATA0 for the first packet, then alternating
    bl usb_device_offer_packet
1:  peek BUFF_STATUS
    movs r1, #1 << 2
    tst r0, r1
    beq 1b
    poke BUFF_STATUS, 1 << 2
    adds r5, #1
    b next
.ltorg
