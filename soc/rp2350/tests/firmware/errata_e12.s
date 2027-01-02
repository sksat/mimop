@ RP2350-E12 (datasheet D.11.1). The host reads the device descriptor. Reports its first two
@ bytes, or 0 if the completion is lost. errata_e2e.rs loses it once after READY is set.
@ A faster clk_sys avoids the erratum. WORKAROUND is a driver that retries without one.

.include "errata.inc"
.equ RESETS_CLR, 0x40023000
.equ RESET_USBCTRL, 1 << 28
.equ RESET_PLL_USB, 1 << 15
.equ XOSC, 0x40048000
.equ PLL_USB, 0x40058000
.equ CLK_USB_CTRL, 0x40010060
.equ USB_WAIT, 20000
.include "errata_usb.inc"
.include "errata_usb_host_status.inc"
