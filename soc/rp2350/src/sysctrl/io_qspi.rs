//! RP2350 IO_QSPI register block.

use super::reg_spec::{self, RegSpec};
use essiun_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4003_0000;

// Writable masks from pico-sdk 2.3.1; §5.2.2 sets the image-boot pad state.
const IO_QSPI_SPECS: &[RegSpec] = &[
    RegSpec {
        offset: 0x00000000,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_USBPHY_DP_STATUS
    RegSpec {
        offset: 0x00000004,
        reset: 0x0000001f,
        writable: 0x3003f01f,
    }, // IO_QSPI_USBPHY_DP_CTRL
    RegSpec {
        offset: 0x00000008,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_USBPHY_DM_STATUS
    RegSpec {
        offset: 0x0000000c,
        reset: 0x0000001f,
        writable: 0x3003f01f,
    }, // IO_QSPI_USBPHY_DM_CTRL
    RegSpec {
        offset: 0x00000010,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_GPIO_QSPI_SCLK_STATUS
    RegSpec {
        offset: 0x00000014,
        reset: 0x00000000,
        writable: 0x3003f01f,
    }, // IO_QSPI_GPIO_QSPI_SCLK_CTRL
    RegSpec {
        offset: 0x00000018,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_GPIO_QSPI_SS_STATUS
    RegSpec {
        offset: 0x0000001c,
        reset: 0x00000000,
        writable: 0x3003f01f,
    }, // IO_QSPI_GPIO_QSPI_SS_CTRL
    RegSpec {
        offset: 0x00000020,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_GPIO_QSPI_SD0_STATUS
    RegSpec {
        offset: 0x00000024,
        reset: 0x00000000,
        writable: 0x3003f01f,
    }, // IO_QSPI_GPIO_QSPI_SD0_CTRL
    RegSpec {
        offset: 0x00000028,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_GPIO_QSPI_SD1_STATUS
    RegSpec {
        offset: 0x0000002c,
        reset: 0x00000000,
        writable: 0x3003f01f,
    }, // IO_QSPI_GPIO_QSPI_SD1_CTRL
    RegSpec {
        offset: 0x00000030,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_GPIO_QSPI_SD2_STATUS
    RegSpec {
        offset: 0x00000034,
        reset: 0x00000000,
        writable: 0x3003f01f,
    }, // IO_QSPI_GPIO_QSPI_SD2_CTRL
    RegSpec {
        offset: 0x00000038,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_GPIO_QSPI_SD3_STATUS
    RegSpec {
        offset: 0x0000003c,
        reset: 0x00000000,
        writable: 0x3003f01f,
    }, // IO_QSPI_GPIO_QSPI_SD3_CTRL
    RegSpec {
        offset: 0x00000200,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_IRQSUMMARY_PROC0_SECURE
    RegSpec {
        offset: 0x00000204,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_IRQSUMMARY_PROC0_NONSECURE
    RegSpec {
        offset: 0x00000208,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_IRQSUMMARY_PROC1_SECURE
    RegSpec {
        offset: 0x0000020c,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_IRQSUMMARY_PROC1_NONSECURE
    RegSpec {
        offset: 0x00000210,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_IRQSUMMARY_DORMANT_WAKE_SECURE
    RegSpec {
        offset: 0x00000214,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_IRQSUMMARY_DORMANT_WAKE_NONSECURE
    RegSpec {
        offset: 0x00000218,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_INTR
    RegSpec {
        offset: 0x0000021c,
        reset: 0x00000000,
        writable: 0xffffffff,
    }, // IO_QSPI_PROC0_INTE
    RegSpec {
        offset: 0x00000220,
        reset: 0x00000000,
        writable: 0xffffffff,
    }, // IO_QSPI_PROC0_INTF
    RegSpec {
        offset: 0x00000224,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_PROC0_INTS
    RegSpec {
        offset: 0x00000228,
        reset: 0x00000000,
        writable: 0xffffffff,
    }, // IO_QSPI_PROC1_INTE
    RegSpec {
        offset: 0x0000022c,
        reset: 0x00000000,
        writable: 0xffffffff,
    }, // IO_QSPI_PROC1_INTF
    RegSpec {
        offset: 0x00000230,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_PROC1_INTS
    RegSpec {
        offset: 0x00000234,
        reset: 0x00000000,
        writable: 0xffffffff,
    }, // IO_QSPI_DORMANT_WAKE_INTE
    RegSpec {
        offset: 0x00000238,
        reset: 0x00000000,
        writable: 0xffffffff,
    }, // IO_QSPI_DORMANT_WAKE_INTF
    RegSpec {
        offset: 0x0000023c,
        reset: 0x00000000,
        writable: 0x00000000,
    }, // IO_QSPI_DORMANT_WAKE_INTS
];

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IoQspi {
    #[serde(with = "essiun_core::state::array")]
    regs: [u32; 0x240 / 4],
}

impl Default for IoQspi {
    fn default() -> Self {
        let mut regs = [0; 0x240 / 4];
        // §5.2.2 prepares QSPI pads for flash image boot; QMI is FUNCSEL 0.
        for spec in IO_QSPI_SPECS {
            regs[(spec.offset / 4) as usize] = spec.reset;
        }
        Self { regs }
    }
}

impl IoQspi {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x224 | 0x230 | 0x23c => {
                let enable = self.regs[((off - 8) / 4) as usize];
                let force = self.regs[((off - 4) / 4) as usize];
                (self.regs[0x218 / 4] | force) & enable
            }
            _ => reg_spec::spec_read(&self.regs, IO_QSPI_SPECS, off),
        }
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind) {
        reg_spec::spec_write(&mut self.regs, IO_QSPI_SPECS, off, val, kind);
    }
}
