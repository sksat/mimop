//! FIFO SPI (RM0444 §34, RM0351 §42). Use read_lanes for byte accesses
//! to DR. A halfword or word access transfers up to two bytes, low byte first.
//! LDMATX and LDMARX retain the DMA parity hints. The SoC supplies
//! actual access widths, so the hints do not alter packing or requests.
pub mod bit {
    pub use crate::ip::spi::bit::{
        CR1_BIDIMODE, CR1_BIDIOE, CR1_BR_MASK, CR1_BR_SHIFT, CR1_CPHA, CR1_CPOL, CR1_CRCEN,
        CR1_CRCNEXT, CR1_LSBFIRST, CR1_MSTR, CR1_RXONLY, CR1_SPE, CR1_SSI, CR1_SSM, CR2_ERRIE,
        CR2_FRF, CR2_RXDMAEN, CR2_RXNEIE, CR2_SSOE, CR2_TXDMAEN, CR2_TXEIE, I2SCFGR_I2SMOD, SR_BSY,
        SR_CRCERR, SR_FRE, SR_MODF, SR_OVR, SR_RXNE, SR_TXE,
    };
    pub const CR1_CRCL: u32 = 1 << 11;
    pub const CR2_NSSP: u32 = 1 << 3;
    pub const CR2_DS_SHIFT: u32 = 8;
    pub const CR2_DS_MASK: u32 = 15 << CR2_DS_SHIFT;
    pub const CR2_DS_8BIT: u32 = 7 << CR2_DS_SHIFT;
    pub const CR2_FRXTH: u32 = 1 << 12;
    pub const CR2_LDMARX: u32 = 1 << 13;
    pub const CR2_LDMATX: u32 = 1 << 14;
    pub const SR_FRLVL_SHIFT: u32 = 9;
    pub const SR_FTLVL_SHIFT: u32 = 11;
    // RM0444 §34.7.2 and RM0351 §42.6.2.
    pub const CR2_WRITABLE: u32 = 0x7fff;
}
use crate::ip::spi::{Controller, Generation};
pub use crate::ip::spi::{SpiBus, reg};
use bit::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SpiV2Capabilities {
    pub i2s: bool,
}

impl SpiV2Capabilities {
    /// G071 SPI1.
    pub const I2S: Self = Self { i2s: true };
    /// G071 SPI2 and L476 SPI1..3.
    pub const BASIC: Self = Self { i2s: false };
}

pub trait SpiV2Instance: Copy {
    fn capabilities(self) -> SpiV2Capabilities;
}

impl SpiV2Instance for SpiV2Capabilities {
    fn capabilities(self) -> SpiV2Capabilities {
        self
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct V2<I>(I);
pub type SpiV2<I = SpiV2Capabilities> = Controller<V2<I>>;
impl<I: SpiV2Instance> SpiV2<I> {
    pub fn new(instance: I) -> Self {
        Self::init(V2(instance))
    }

    pub fn instance(&self) -> I {
        self.id.0
    }
}

impl<I: SpiV2Instance> Generation for V2<I> {
    const FIFO: bool = true;
    fn pulse(cr1: u32, cr2: u32) -> bool {
        cr1 & (CR1_CPHA | CR1_SSM) == 0 && cr2 & (CR2_SSOE | CR2_NSSP) == CR2_SSOE | CR2_NSSP
    }
    fn cr2_mask(self) -> u32 {
        CR2_WRITABLE
    }

    fn i2s(self) -> bool {
        self.0.capabilities().i2s
    }

    // RM0444 §34.7.2 and RM0351 §42.6.2 override both SVD resets.
    fn normalize_cr2(value: u32) -> u32 {
        if (value & CR2_DS_MASK) >> CR2_DS_SHIFT < 3 {
            (value & !CR2_DS_MASK) | CR2_DS_8BIT
        } else {
            value
        }
    }
    fn bits(_: u32, cr2: u32) -> u8 {
        ((cr2 & CR2_DS_MASK) >> CR2_DS_SHIFT) as u8 + 1
    }
    fn status(cr2: u32, tx: usize, rx: usize) -> u32 {
        // The three-quarter level shares the half-full encoding.
        fn level(bytes: usize) -> u32 {
            match bytes {
                0 => 0,
                1 => 1,
                2 | 3 => 2,
                _ => 3,
            }
        }
        let threshold = if cr2 & CR2_FRXTH != 0 { 1 } else { 2 };
        level(tx) << SR_FTLVL_SHIFT
            | level(rx) << SR_FRLVL_SHIFT
            | (if tx <= 2 { SR_TXE } else { 0 })
            | (if rx >= threshold { SR_RXNE } else { 0 })
    }
}
