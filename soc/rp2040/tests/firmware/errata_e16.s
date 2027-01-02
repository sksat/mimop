@ RP2040-E16 (datasheet B.5.6). The host reads the device descriptor. Reports its first two
@ bytes, or 0 if the completion is lost. errata_e2e.rs loses it once after READY is set.
@ clk_sys runs from PLL_USB, as in the boot ROM. WORKAROUND runs it faster than clk_usb.

.include "errata.inc"
.include "errata_usb.inc"
.include "errata_usb_host_status.inc"
