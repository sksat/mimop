@ USB controller at register level for the errata firmware of both RP chips, in Armv6-M code.
@ The including file defines the addresses RESETS_CLR (the clear alias of RESETS_RESET), XOSC,
@ PLL_USB and CLK_USB_CTRL, the bits RESET_USBCTRL and RESET_PLL_USB, the number of
@ loops USB_WAIT of 8 cycles that take about 1 ms, and the macros `report` and `finish`.

.equ DPRAM, 0x50100000
.equ SETUP_PACKET, DPRAM
.equ DEVICE_EP1_IN_CTRL, DPRAM + 0x08
.equ BUFFER_CTRL, DPRAM + 0x80      @ EP0 IN of a device, EPX of a host
.equ EPX_CTRL, DPRAM + 0x100
.equ DATA, DPRAM + 0x180

.equ USB, 0x50110000
.equ ADDR_ENDP, USB + 0x00
.equ ADDR_ENDP1, USB + 0x04
.equ MAIN_CTRL, USB + 0x40
.equ SOF_RD, USB + 0x48
.equ SIE_CTRL, USB + 0x4C
.equ SIE_STATUS, USB + 0x50
.equ INT_EP_CTRL, USB + 0x54
.equ BUFF_STATUS, USB + 0x58
.equ BUFF_CPU_SHOULD_HANDLE, USB + 0x5C
.equ EP_ABORT, USB + 0x60
.equ USB_MUXING, USB + 0x74
.equ USB_PWR, USB + 0x78
.equ INTR, USB + 0x8C

.equ HOST_SIE_CTRL, 0x8E00          @ PULLDOWN_EN, VBUS_EN, KEEP_ALIVE_EN, SOF_EN
.equ START_TRANS, 1 << 0
.equ SEND_SETUP, 1 << 1
.equ SEND_DATA, 1 << 2
.equ RECEIVE_DATA, 1 << 3
.equ STOP_TRANS, 1 << 4
.equ RESET_BUS, 1 << 13

.equ SPEED, 3 << 8
.equ TRANS_COMPLETE, 1 << 18
.equ RX_TIMEOUT, 1 << 27
.equ NAK_REC, 1 << 28
.equ DATA_SEQ_ERROR, 1 << 31

.equ BUFFER_FULL, 1 << 15
.equ BUFFER_LAST, 1 << 14
.equ BUFFER_DATA1, 1 << 13
.equ BUFFER_AVAILABLE, 1 << 10

.equ EP_ENABLE, 1 << 31
.equ EP_INTERRUPT_PER_BUFFER, 1 << 29
.equ EP_BULK, 2 << 26
.equ EP_INTERRUPT, 3 << 26

.equ HOST_SOF, 1 << 2

@ Clobbers r0 and r1.
.macro poke address, value
    ldr r0, =\address
    ldr r1, =\value
    str r1, [r0]
.endm

@ Loads into r0.
.macro peek address
    ldr r0, =\address
    ldr r0, [r0]
.endm

@ Returns the bits \mask of SIE_STATUS in r0 as soon as one is set, or 0 after about 1 ms.
.macro wait_status mask
    ldr r0, =\mask
    bl usb_wait_status
.endm

.text
.thumb_func
usb_wait_status:
    ldr r1, =SIE_STATUS
    ldr r2, =USB_WAIT
1:  ldr r3, [r1]
    tst r3, r0
    bne 2f
    subs r2, #1
    bne 1b
2:  ands r0, r3
    bx lr

@ Makes 12 MHz * \feedback / \div1 / \div2. The PLL is out of reset.
.macro pll_start pll, feedback, div1, div2
    poke \pll, 1                     @ REFDIV
    poke \pll + 0x8, \feedback
    poke \pll + 0xC, \div1 << 16 | \div2 << 12
    poke \pll + 0x4, 1 << 3          @ power up all but the post dividers
1:  peek \pll
    asrs r0, #31                    @ LOCK
    beq 1b
    poke \pll + 0x4, 0
.endm

.thumb_func
usb_clock_start:
    poke XOSC, 0xFABAA0
1:  peek XOSC + 4
    asrs r0, #31                    @ STABLE
    beq 1b
    poke RESETS_CLR, RESET_PLL_USB | RESET_USBCTRL
    pll_start PLL_USB, 100, 5, 5    @ 48 MHz
    poke CLK_USB_CTRL, 1 << 11      @ ENABLE, from PLL_USB
    bx lr

.thumb_func
usb_host_start:
    push {lr}
    bl usb_clock_start
    poke USB_MUXING, 9              @ TO_PHY, SOFTCON
    poke MAIN_CTRL, 3               @ CONTROLLER_EN, HOST_NDEVICE
    poke SIE_CTRL, HOST_SIE_CTRL
    poke EPX_CTRL, (EP_ENABLE | EP_INTERRUPT_PER_BUFFER | (DATA - DPRAM))
1:  peek SIE_STATUS                 @ until a device is connected
    ldr r1, =SPEED
    tst r0, r1
    beq 1b
    pop {pc}
.ltorg

@ Waits for the start of a frame, so that the next one is a millisecond away.
.thumb_func
usb_wait_frame:
    peek SOF_RD
    ldr r1, =INTR
    movs r2, #HOST_SOF
1:  ldr r0, [r1]
    tst r0, r2
    beq 1b
    bx lr

@ Starts a transaction of endpoint 0 or EPX. r0: buffer control, r1: START_TRANS and the
@ direction. Returns SIE_STATUS at its end, or 0.
.thumb_func
usb_host_transaction:
    push {lr}
    bl usb_host_begin
    wait_status (TRANS_COMPLETE | RX_TIMEOUT | NAK_REC)
    pop {pc}

.thumb_func
usb_host_begin:
    push {r4, lr}
    ldr r2, =SIE_STATUS
    ldr r3, =0xFFF00000 | TRANS_COMPLETE
    str r3, [r2]
    ldr r2, =BUFF_STATUS
    ldr r3, [r2]
    str r3, [r2]
    ldr r2, =BUFFER_CTRL
    movs r3, #BUFFER_AVAILABLE >> 8
    lsls r3, #8
    mov r4, r0
    bics r4, r3
    str r4, [r2]
    nop
    nop
    nop
    str r0, [r2]                    @ AVAILABLE last, as §4.1.2.5.1 of the RP2040 asks for
    ldr r2, =SIE_CTRL
    ldr r3, =HOST_SIE_CTRL
    orrs r1, r3
    str r1, [r2]
    pop {r4, pc}

@ SETUP of GET_DESCRIPTOR(device). r0: wLength.
.thumb_func
usb_host_get_descriptor:
    push {lr}
    ldr r1, =SETUP_PACKET
    ldr r2, =0x01000680
    str r2, [r1]
    lsls r0, #16
    str r0, [r1, #4]
    movs r0, #0
    movs r1, #START_TRANS | SEND_SETUP
    bl usb_host_transaction
    pop {pc}
.ltorg

@ Reads 16 bytes of the device descriptor in one transaction of two packets, which use the same
@ buffer.
.thumb_func
usb_host_read_16_bytes:
    push {lr}
    movs r0, #16
    bl usb_host_get_descriptor
    ldr r0, =BUFFER_DATA1 | BUFFER_AVAILABLE | 8
    movs r1, #START_TRANS | RECEIVE_DATA
    bl usb_host_begin
1:  peek BUFF_STATUS
    lsrs r1, r0, #1
    bcc 1b
    poke BUFF_STATUS, 1
    poke BUFFER_CTRL, BUFFER_LAST | 8
    nop
    nop
    nop
    poke BUFFER_CTRL, BUFFER_LAST | BUFFER_AVAILABLE | 8
    wait_status TRANS_COMPLETE
    pop {pc}

@ SET_CONFIGURATION(1).
.thumb_func
usb_host_configure:
    push {lr}
    poke SETUP_PACKET, 0x00010900
    poke SETUP_PACKET + 4, 0
    movs r0, #0
    movs r1, #START_TRANS | SEND_SETUP
    bl usb_host_transaction
    ldr r0, =BUFFER_LAST | BUFFER_DATA1 | BUFFER_AVAILABLE
    movs r1, #START_TRANS | RECEIVE_DATA
    bl usb_host_transaction
    pop {pc}
.ltorg

@ Powers the device controller without the pull-up that connects it.
.thumb_func
usb_device_start:
    push {lr}
    bl usb_clock_start
    poke USB_MUXING, 9              @ TO_PHY, SOFTCON
    poke USB_PWR, 0xC               @ VBUS_DETECT and its override
    poke MAIN_CTRL, 1               @ CONTROLLER_EN
    poke DEVICE_EP1_IN_CTRL, EP_ENABLE | EP_INTERRUPT_PER_BUFFER | EP_BULK | (DATA - DPRAM)
    pop {pc}

.thumb_func
usb_device_connect:
    poke SIE_CTRL, 1 << 16          @ PULLUP_EN
    bx lr

@ Offers one byte of DATA on endpoint 1 IN. r0: 0 or BUFFER_DATA1.
.thumb_func
usb_device_offer_packet:
    ldr r1, =BUFFER_FULL | BUFFER_LAST | 1
    orrs r0, r1
    ldr r1, =BUFFER_CTRL + 8
    str r0, [r1]
    ldr r2, =BUFFER_AVAILABLE
    orrs r0, r2
    nop
    nop
    str r0, [r1]
    bx lr
.ltorg
