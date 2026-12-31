//! Power control registers (RM0383 §5.4).
use crate::{chip::F4Chip, f411::Stm32f411, merge};
pub type Pwr = F4Pwr<Stm32f411>;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// STM32 power control register state.
#[serde(bound = "")]
pub struct F4Pwr<C: F4Chip> {
    #[serde(skip)]
    chip: std::marker::PhantomData<C>,
    cr: u32,
    csr: u32,
}

impl<C: F4Chip> F4Pwr<C> {
    pub(crate) fn wake(&mut self) {
        self.csr |= 1;
    }
    pub(crate) fn standby_reset(&mut self, old: &Self) {
        self.csr = 2 | (old.csr & 1);
    }
    /// Create reset power control registers.
    pub fn new() -> Self {
        Self {
            chip: std::marker::PhantomData,
            cr: C::PWR_CR_RESET,
            csr: 0,
        }
    }
    /// Writable bits at a power control register offset.
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            0 => C::PWR_WRITABLE[0],
            4 => C::PWR_WRITABLE[1],
            _ => 0,
        }
    }
    /// Read a power control register.
    pub fn read(&self, offset: u32, pll_on: bool) -> u32 {
        match offset {
            0 => self.cr,
            4 => self.csr | C::pwr_ready(self.cr, pll_on),
            _ => 0,
        }
    }
    /// Write a power control register with HSI or HSE selected.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32, pll_on: bool) {
        self.write_with_source(offset, value, lanes, pll_on, None);
    }

    pub(crate) fn write_with_source(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
        pll_on: bool,
        rcc: Option<&crate::rcc::F4Rcc<C>>,
    ) {
        match offset {
            0 => {
                if value & lanes & (1 << 2) != 0 {
                    self.csr &= !(1 << 0);
                }
                if value & lanes & (1 << 3) != 0 {
                    self.csr &= !(1 << 1);
                }
                let mask = Self::writable_mask(0) & !0xc & if pll_on { !0xc000 } else { !0 };
                self.cr = C::pwr_cr_write(self.cr, merge(self.cr, value, lanes, mask), rcc);
            }
            4 => {
                self.csr = merge(self.csr, value, lanes, C::PWR_WRITABLE[1] & !C::PWR_CSR_W1C);
                self.csr &= !(value & lanes & C::PWR_CSR_W1C);
            }
            _ => {}
        }
    }
}

impl<C: F4Chip> Default for F4Pwr<C> {
    fn default() -> Self {
        Self::new()
    }
}
