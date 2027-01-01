//! ST peripheral IP register models and engines shared by STM32 SoC crates.
//! SPI v1 serves F1/F4, SPI v2 serves G0/L4, and SPI v3 serves H743.
//! I2C v1 serves F1/F4 and I2C v2 serves G0/L4 in seven-bit master mode.
//! USART v1 serves F1/F4; USART v2 serves G0 and L4 USART and LPUART instances.
//! Stream DMA (`dma`) and channel DMA (`dma_channel`) have separate engines;
//! `dma_cselr` and `dmamux` model request selection independently of both.
//! SoC crates own instance identities and capability tables, base addresses, RCC identities,
//! IRQ/DMA request wiring, clocks, and bus decode.
pub mod adc;
pub mod bxcan;
pub mod comp;
pub mod crc;
pub mod cryp;
mod crypto;
pub mod dac;
pub mod dfsdm;
pub mod dma;
pub mod dma_channel;
pub mod dma_cselr;
pub mod dmamux;
pub mod dwc2;
pub mod eth;
pub mod fmc;
pub mod gpio;
pub mod gpio_f1;
pub mod hash;
pub mod i2c;
pub mod i2c_line;
pub mod i2c_v2;
pub mod iwdg;
pub mod lptim;
pub mod opamp;
pub mod quadspi;
pub mod rtc_clock;
pub mod rtc_v2;
pub mod sai;
pub mod serial;
pub mod spdifrx;
pub mod spi;
pub mod spi_cs;
pub mod spi_v2;
pub mod spi_v3;
pub mod tim;
pub mod usart;
pub mod usart_v2;
pub mod usb_fs;
pub mod vrefbuf;
pub use mimop::usb::link as usb_link;
pub mod wwdg;

/// SoC integration: merge byte lanes with writable bits; callers supply the register's writable mask.
pub fn merge(old: u32, value: u32, byte_mask: u32, writable: u32) -> u32 {
    (old & !(byte_mask & writable)) | (value & byte_mask & writable)
}

#[test]
fn reset_flags_accumulate_after_rmvf() {
    use ResetCause::*;
    for (cause, csr, rsr) in [
        (Pin, 26, 22),
        (Software, 28, 24),
        (Iwdg, 29, 26),
        (Wwdg, 30, 28),
    ] {
        assert_eq!(cause.csr(), (1 << 26) | (1 << csr));
        assert_eq!(cause.rsr(), (1 << 17) | (1 << 22) | (1 << rsr));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetCause {
    Pin,
    Software,
    Iwdg,
    Wwdg,
    DeepWake,
    LowPower,
    Options,
}
impl ResetCause {
    pub fn csr(self) -> u32 {
        // A normal Standby wake is not a low-power entry failure (LPWRRSTF).
        if self == Self::DeepWake {
            return 0;
        }
        const PINRSTF: u32 = 1 << 26;
        PINRSTF
            | match self {
                Self::Pin | Self::DeepWake => 0,
                Self::Software => 1 << 28,
                Self::Iwdg => 1 << 29,
                Self::Wwdg => 1 << 30,
                Self::LowPower => 1 << 31,
                Self::Options => 1 << 25,
            }
    }
    // RM0433 Table 56
    pub fn rsr(self) -> u32 {
        const PINRSTF: u32 = 1 << 22;
        const CPURSTF: u32 = 1 << 17;
        PINRSTF
            | CPURSTF
            | match self {
                Self::Pin | Self::DeepWake => 0,
                Self::Software => 1 << 24,
                Self::Iwdg => 1 << 26,
                Self::Wwdg => 1 << 28,
                Self::LowPower => 1 << 30,
                Self::Options => 0,
            }
    }
}
pub mod fdcan;
pub mod flash;
pub mod ramecc;
