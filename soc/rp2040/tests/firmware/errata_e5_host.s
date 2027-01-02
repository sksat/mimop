@ RP2040-E5 (datasheet B.5.4), USB host. Resets the bus and keeps it busy with polls of another
@ device, as a hub does. Reports whether the device answers a SETUP packet within 2 ms of polls.

.include "errata.inc"
.include "errata_usb.inc"

@ Polls address 3 about every 100 us.
.macro poll
    poke ADDR_ENDP, 1 << 16 | 3
    ldr r0, =BUFFER_LAST | BUFFER_AVAILABLE | 8
    movs r1, #START_TRANS | RECEIVE_DATA
    bl usb_host_transaction
    delay_us 100
.endm

.thumb_func
start:
    bl usb_host_start
    poke SIE_CTRL, HOST_SIE_CTRL | RESET_BUS
    delay_us 10100
    movs r5, #10
1:  poll
    subs r5, #1
    bne 1b

    movs r5, #10
1:  poke ADDR_ENDP, 0
    movs r0, #8
    bl usb_host_get_descriptor
    lsrs r6, r0, #19                @ TRANS_COMPLETE into the carry
    bcs answered
    poll
    subs r5, #1
    bne 1b
    movs r0, #0
    report r0
    finish
answered:
    movs r0, #1
    report r0
    finish
.ltorg
