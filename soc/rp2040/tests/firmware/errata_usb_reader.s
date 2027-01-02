@ USB host that reads PACKETS packets of endpoint 1 from the device at address 0. Reports the
@ first byte of each, or 0 if none arrives in 5 ms. It expects different bytes, and ignores a
@ packet that the device repeats because it did not get the acknowledgement.

.include "errata.inc"
.include "errata_usb.inc"

.thumb_func
start:
    bl usb_host_start
    poke ADDR_ENDP, 1 << 16
    poke EPX_CTRL, EP_ENABLE | EP_INTERRUPT_PER_BUFFER | EP_BULK | (DATA - DPRAM)
    ldr r5, =BUFFER_LAST | BUFFER_AVAILABLE | 64
    movs r6, #0                     @ last byte
next:
    mov r0, r5
    movs r1, #START_TRANS | RECEIVE_DATA
    bl usb_host_begin
    movs r4, #5
1:  wait_status (TRANS_COMPLETE | DATA_SEQ_ERROR)
    cmp r0, #0
    bne 2f
    subs r4, #1
    bne 1b
    poke SIE_CTRL, HOST_SIE_CTRL | STOP_TRANS
    movs r0, #0
    b 3f
2:  ldr r1, =BUFFER_DATA1
    eors r5, r1
    lsls r0, #1                     @ DATA_SEQ_ERROR into the carry
    bcs next
    ldr r0, =DATA
    ldrb r0, [r0]
    cmp r0, r6
    beq next
    mov r6, r0
3:  report r0
    ldr r0, =REPORT + 4 * PACKETS
    cmp r7, r0
    bne next
    finish
.ltorg
