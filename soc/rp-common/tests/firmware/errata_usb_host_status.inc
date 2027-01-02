@ The including file defines RESET_PLL_SYS, PLL_SYS and CLK_SYS_CTRL as well.
.equ READY, 0x20008000
.equ CLK_SYS_AUX, 1
.equ FROM_PLL_SYS, 0 << 5
.equ FROM_PLL_USB, 1 << 5

.thumb_func
start:
    bl usb_host_start
.if WORKAROUND
    poke RESETS_CLR, RESET_PLL_SYS
    pll_start PLL_SYS, 125, 6, 2    @ 125 MHz
    poke CLK_SYS_CTRL, FROM_PLL_SYS
    poke CLK_SYS_CTRL, FROM_PLL_SYS | CLK_SYS_AUX
.else
    poke CLK_SYS_CTRL, FROM_PLL_USB
    poke CLK_SYS_CTRL, FROM_PLL_USB | CLK_SYS_AUX
.endif
    b 1f
.ltorg
1:  movs r0, #8
    bl usb_host_get_descriptor
    bl usb_wait_frame
    poke READY, 1
    ldr r0, =BUFFER_LAST | BUFFER_DATA1 | BUFFER_AVAILABLE | 8
    movs r1, #START_TRANS | RECEIVE_DATA
    bl usb_host_transaction
    cmp r0, #0
    beq 1f
    ldr r0, =DATA
    ldrh r0, [r0]
1:  report r0
    finish
.ltorg
