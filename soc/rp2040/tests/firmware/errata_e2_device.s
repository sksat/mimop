@ RP2040-E2 (datasheet B.5.1), USB device. Cancels a packet for endpoint 1 IN after the host may
@ have asked for it, then offers another one. errata_usb_reader.s is the host.

.include "errata.inc"
.include "errata_usb.inc"

.equ STALE, 0x11
.equ FRESH, 0x22

.thumb_func
start:
    bl usb_device_start
    poke DATA, STALE
    movs r0, #0                     @ DATA0
    bl usb_device_offer_packet
.if WORKAROUND
    poke BUFFER_CTRL + 8, 0         @ take AVAILABLE back
.else
    poke EP_ABORT, 1 << 2
.endif
    bl usb_device_connect
    delay_us 1000
    poke EP_ABORT, 0
    poke DATA, FRESH
    movs r0, #0                     @ DATA0
    bl usb_device_offer_packet
    b .
.ltorg
