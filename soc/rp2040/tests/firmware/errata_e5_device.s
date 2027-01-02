@ RP2040-E5 (datasheet B.5.4), USB device. Connects and waits for the bus reset.

.include "errata.inc"
.include "errata_usb.inc"

.equ GPIO15_CTRL, 0x4001407C
.equ GPIO15_PAD, 0x4001C040
.equ PHY_DIRECT, USB + 0x7C
.equ PHY_DIRECT_OVERRIDE, USB + 0x80
.equ DP_PULLUP_EN, 1 << 1
.equ DP_PULLUP_EN_OVERRIDE_EN, 1 << 2
.equ LINE_STATE, 3 << 2
.equ CONNECTED, 1 << 16
.equ BUS_RESET, 1 << 19

.thumb_func
start:
    bl usb_device_start
    bl usb_device_connect
1:  peek SIE_STATUS
    ldr r1, =BUS_RESET
    tst r0, r1
    beq 1b
    poke SIE_STATUS, BUS_RESET
.if WORKAROUND                      @ pico_fix/rp2040_usb_device_enumeration
1:  peek SIE_STATUS
    movs r1, #LINE_STATE
    tst r0, r1                      @ SE0
    beq 1b
    poke RESETS_CLR, 1 << 5 | 1 << 8 @ IO_BANK0, PADS_BANK0
    poke GPIO15_PAD, 0x5E           @ IE, PUE and PDE: bus keeper
    poke GPIO15_CTRL, 3 << 16 | 2 << 12 | 8 @ INOVER high, OEOVER low, USB debug muxing
    poke PHY_DIRECT, DP_PULLUP_EN
    poke PHY_DIRECT_OVERRIDE, DP_PULLUP_EN_OVERRIDE_EN
    poke USB_MUXING, 1 << 2 | 1 << 3 @ TO_DIGITAL_PAD, SOFTCON
    delay_us 1000
1:  peek SIE_STATUS
    ldr r1, =CONNECTED
    tst r0, r1
    beq 1b
    poke USB_MUXING, 1 << 0 | 1 << 3 @ TO_PHY, SOFTCON
    poke PHY_DIRECT_OVERRIDE, 0
    poke GPIO15_CTRL, 0x1F
.endif
    b .
.ltorg
