.equ READY, 0x20008000

.thumb_func
start:
    bl usb_host_start
retry:
    movs r0, #8
    bl usb_host_get_descriptor
    bl usb_wait_frame
    poke READY, 1
    ldr r0, =BUFFER_LAST | BUFFER_DATA1 | BUFFER_AVAILABLE | 8
    movs r1, #START_TRANS | RECEIVE_DATA
    bl usb_host_transaction
    cmp r0, #0
    bne complete
.if WORKAROUND
    poke SIE_CTRL, HOST_SIE_CTRL | STOP_TRANS
    b retry
.else
    report r0
    finish
.endif

complete:
    ldr r0, =DATA
    ldrh r0, [r0]
    report r0
    finish
.ltorg
