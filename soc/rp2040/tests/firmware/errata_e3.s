@ RP2040-E3 (datasheet B.5.2), USB host. Polls a keyboard after a control transfer.
@ errata_e2e.rs presses a key after READY is set. Reports the length of the report of the
@ keyboard, from the half of the buffer control register that the driver looks at.

.include "errata.inc"
.include "errata_usb.inc"

.equ READY, 0x20008000
.equ INTERRUPT_EP1_CTRL, DPRAM + 0x08
.equ EP1_BUFFER_CTRL, DPRAM + 0x88

.thumb_func
start:
    bl usb_host_start
    bl usb_host_configure

    poke EP1_BUFFER_CTRL, BUFFER_LAST | BUFFER_AVAILABLE | 8
    poke INTERRUPT_EP1_CTRL, EP_ENABLE | EP_INTERRUPT_PER_BUFFER | EP_INTERRUPT | 0x200
    poke ADDR_ENDP1, 1 << 16
    poke BUFF_STATUS, 0xFFFFFFFF
    poke INT_EP_CTRL, 1 << 1
    poke READY, 1
1:  peek BUFF_STATUS
    movs r1, #1 << 2
    tst r0, r1
    beq 1b

    peek EP1_BUFFER_CTRL
.if !WORKAROUND                     @ interrupt endpoints have one buffer
    mov r2, r0
    peek BUFF_CPU_SHOULD_HANDLE
    tst r0, r1
    beq 1f
    lsrs r2, #16
1:  mov r0, r2
.endif
    lsls r0, #22
    lsrs r0, #22
    report r0
    finish
.ltorg
