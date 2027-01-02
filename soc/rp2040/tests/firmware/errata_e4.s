@ RP2040-E4 (datasheet B.5.3), USB host. Reads a descriptor in two packets with one buffer.
@ Reports the length of the second packet from the buffer control register, 0 without FULL.

.include "errata.inc"
.include "errata_usb.inc"

.thumb_func
start:
    bl usb_host_start
    bl usb_host_read_16_bytes
    peek BUFFER_CTRL
.if WORKAROUND
    mov r2, r0
    peek BUFF_CPU_SHOULD_HANDLE
    lsls r0, #31
    beq 1f
    lsrs r2, #16
1:  mov r0, r2
.endif
    movs r1, #0
    lsrs r2, r0, #16                @ FULL into the carry
    bcc 1f
    lsls r1, r0, #22
    lsrs r1, #22
1:  report r1
    finish
.ltorg
