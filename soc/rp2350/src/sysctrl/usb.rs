//! RP2350 USBCTRL registers and USB DPRAM.

use super::reg_spec::{self, RegSpec};
use essiun_rp_common::write_kind::WriteKind;

pub const REGS_BASE: u32 = 0x5011_0000;
pub const DPRAM_BASE: u32 = 0x5010_0000;

// Values and persistent RW masks from pico-sdk 2.3.1 RP2350 register headers.
const USB_SPECS: &[RegSpec] = &[
    RegSpec {
        offset: 0x00000000,
        reset: 0x00000000,
        writable: 0x000f007f,
    }, // USB_ADDR_ENDP
    RegSpec {
        offset: 0x00000004,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP1
    RegSpec {
        offset: 0x00000008,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP2
    RegSpec {
        offset: 0x0000000c,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP3
    RegSpec {
        offset: 0x00000010,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP4
    RegSpec {
        offset: 0x00000014,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP5
    RegSpec {
        offset: 0x00000018,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP6
    RegSpec {
        offset: 0x0000001c,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP7
    RegSpec {
        offset: 0x00000020,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP8
    RegSpec {
        offset: 0x00000024,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP9
    RegSpec {
        offset: 0x00000028,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP10
    RegSpec {
        offset: 0x0000002c,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP11
    RegSpec {
        offset: 0x00000030,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP12
    RegSpec {
        offset: 0x00000034,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP13
    RegSpec {
        offset: 0x00000038,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP14
    RegSpec {
        offset: 0x0000003c,
        reset: 0x00000000,
        writable: 0x060f007f,
    }, // USB_ADDR_ENDP15
    RegSpec {
        offset: 0x00000040,
        reset: 0x00000004,
        writable: 0x80000007,
    }, // USB_MAIN_CTRL
    RegSpec {
        offset: 0x00000044,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_SOF_WR
    RegSpec {
        offset: 0x00000048,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_SOF_RD
    RegSpec {
        offset: 0x0000004c,
        reset: 0x00008000,
        writable: 0xff0f8f4e,
    }, // USB_SIE_CTRL
    RegSpec {
        offset: 0x00000050,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_SIE_STATUS
    RegSpec {
        offset: 0x00000054,
        reset: 0x00000000,
        writable: 0x0000fffe,
    }, // USB_INT_EP_CTRL
    RegSpec {
        offset: 0x00000058,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_BUFF_STATUS
    RegSpec {
        offset: 0x0000005c,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_BUFF_CPU_SHOULD_HANDLE
    RegSpec {
        offset: 0x00000060,
        reset: 0x00000000,
        writable: 0xffffffff,
    }, // USB_EP_ABORT
    RegSpec {
        offset: 0x00000064,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_EP_ABORT_DONE
    RegSpec {
        offset: 0x00000068,
        reset: 0x00000000,
        writable: 0x00000003,
    }, // USB_EP_STALL_ARM
    RegSpec {
        offset: 0x0000006c,
        reset: 0x00100010,
        writable: 0x07ff03ff,
    }, // USB_NAK_POLL
    RegSpec {
        offset: 0x00000070,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_EP_STATUS_STALL_NAK
    RegSpec {
        offset: 0x00000074,
        reset: 0x00000001,
        writable: 0x8000001f,
    }, // USB_USB_MUXING
    RegSpec {
        offset: 0x00000078,
        reset: 0x00000000,
        writable: 0x0000003f,
    }, // USB_USB_PWR
    RegSpec {
        offset: 0x0000007c,
        reset: 0x00000000,
        writable: 0x0380ff77,
    }, // USB_USBPHY_DIRECT
    RegSpec {
        offset: 0x00000080,
        reset: 0x00000000,
        writable: 0x00079fff,
    }, // USB_USBPHY_DIRECT_OVERRIDE
    RegSpec {
        offset: 0x00000084,
        reset: 0x00001f1f,
        writable: 0x00001f1f,
    }, // USB_USBPHY_TRIM
    RegSpec {
        offset: 0x00000088,
        reset: 0x000000f8,
        writable: 0x00000fff,
    }, // USB_LINESTATE_TUNING
    RegSpec {
        offset: 0x0000008c,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_INTR
    RegSpec {
        offset: 0x00000090,
        reset: 0x00000000,
        writable: 0x00ffffff,
    }, // USB_INTE
    RegSpec {
        offset: 0x00000094,
        reset: 0x00000000,
        writable: 0x00ffffff,
    }, // USB_INTF
    RegSpec {
        offset: 0x00000098,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_INTS
    RegSpec {
        offset: 0x00000100,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_SOF_TIMESTAMP_RAW
    RegSpec {
        offset: 0x00000104,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_SOF_TIMESTAMP_LAST
    RegSpec {
        offset: 0x00000108,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_SM_STATE
    RegSpec {
        offset: 0x0000010c,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_EP_TX_ERROR
    RegSpec {
        offset: 0x00000110,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // USB_EP_RX_ERROR
    RegSpec {
        offset: 0x00000114,
        reset: 0x00000000,
        writable: 0x000fffff,
    }, // USB_DEV_SM_WATCHDOG
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Usb {
    #[serde(with = "essiun_core::state::array")]
    regs: [u32; 0x118 / 4],
    #[serde(with = "essiun_core::state::array")]
    dpram: [u32; 1024],
    pub enabled: bool,
}

impl Default for Usb {
    fn default() -> Self {
        let mut regs = [0; 0x118 / 4];
        for spec in USB_SPECS {
            regs[(spec.offset / 4) as usize] = spec.reset;
        }
        Self {
            regs,
            dpram: [0; 1024],
            enabled: false,
        }
    }
}

impl Usb {
    pub fn reset_registers_keep_dpram(&mut self) {
        let dpram = self.dpram;
        *self = Self::default();
        self.dpram = dpram;
    }
    pub fn read_regs(&self, off: u32) -> u32 {
        match off {
            0x98 => (self.regs[0x8c / 4] | self.regs[0x94 / 4]) & self.regs[0x90 / 4],
            _ => reg_spec::spec_read(&self.regs, USB_SPECS, off),
        }
    }

    pub fn write_regs(&mut self, off: u32, val: u32, kind: WriteKind) {
        reg_spec::spec_write(&mut self.regs, USB_SPECS, off, val, kind);
        self.enabled |= self.regs[0x40 / 4] & 1 != 0;
    }

    pub fn read_dpram(&self, off: u32) -> u32 {
        self.dpram[(off / 4) as usize]
    }

    pub fn write_dpram(&mut self, off: u32, val: u32, kind: WriteKind) {
        let r = &mut self.dpram[(off / 4) as usize];
        *r = kind.apply(*r, val);
    }
}
