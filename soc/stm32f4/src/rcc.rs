//! Reset and clock control (RM0383 §6.3). Ready and PLL lock are instantaneous.
use crate::{chip::F4Chip, f411::Stm32f411, merge};
pub type Rcc = F4Rcc<Stm32f411>;

/// Register offsets (RM0383).
pub mod reg {
    /// CR offset (RM0383 §6.3).
    pub const CR: u32 = 0x00;
    /// PLLCFGR offset (RM0383 §6.3).
    pub const PLLCFGR: u32 = 0x04;
    /// CFGR offset (RM0383 §6.3).
    pub const CFGR: u32 = 0x08;
    /// CIR offset (RM0383 §6.3).
    pub const CIR: u32 = 0x0c;
    /// AHB1RSTR offset (RM0383 §6.3).
    pub const AHB1RSTR: u32 = 0x10;
    /// AHB2RSTR offset (RM0383 §6.3).
    pub const AHB2RSTR: u32 = 0x14;
    /// APB1RSTR offset (RM0383 §6.3).
    pub const APB1RSTR: u32 = 0x20;
    /// APB2RSTR offset (RM0383 §6.3).
    pub const APB2RSTR: u32 = 0x24;
    /// AHB1ENR offset (RM0383 §6.3).
    pub const AHB1ENR: u32 = 0x30;
    /// AHB2ENR offset (RM0383 §6.3).
    pub const AHB2ENR: u32 = 0x34;
    /// APB1ENR offset (RM0383 §6.3).
    pub const APB1ENR: u32 = 0x40;
    /// APB2ENR offset (RM0383 §6.3).
    pub const APB2ENR: u32 = 0x44;
    /// AHB1LPENR offset (RM0383 §6.3).
    pub const AHB1LPENR: u32 = 0x50;
    /// AHB2LPENR offset (RM0383 §6.3).
    pub const AHB2LPENR: u32 = 0x54;
    /// APB1LPENR offset (RM0383 §6.3).
    pub const APB1LPENR: u32 = 0x60;
    /// APB2LPENR offset (RM0383 §6.3).
    pub const APB2LPENR: u32 = 0x64;
    /// BDCR offset (RM0383 §6.3).
    pub const BDCR: u32 = 0x70;
    /// CSR offset (RM0383 §6.3).
    pub const CSR: u32 = 0x74;
    /// SSCGR offset (RM0383 §6.3).
    pub const SSCGR: u32 = 0x80;
    /// PLLI2SCFGR offset (RM0383 §6.3).
    pub const PLLI2SCFGR: u32 = 0x84;
    /// DCKCFGR offset (RM0383 §6.3).
    pub const DCKCFGR: u32 = 0x8c;
}

/// RCC control fields (RM0383 §6.3).
pub mod bit {
    pub const CR_HSION: u32 = 1 << 0;
    pub const CR_HSIRDY: u32 = 1 << 1;
    pub const CR_HSEON: u32 = 1 << 16;
    pub const CR_HSERDY: u32 = 1 << 17;
    pub const CR_HSEBYP: u32 = 1 << 18;
    pub const CR_CSSON: u32 = 1 << 19;
    pub const CIR_CSSF: u32 = 1 << 7;
    pub const CR_PLLON: u32 = 1 << 24;
    pub const CR_PLLRDY: u32 = 1 << 25;
    pub const CR_PLLI2SON: u32 = 1 << 26;
    pub const CR_PLLI2SRDY: u32 = 1 << 27;
    pub const PLLCFGR_PLLSRC: u32 = 1 << 22;
    pub const CSR_LSION: u32 = 1;
    pub const CSR_LSIRDY: u32 = 1 << 1;
    pub const CSR_RMVF: u32 = 1 << 24;
    pub const BDCR_LSEON: u32 = 1;
    pub const BDCR_LSERDY: u32 = 1 << 1;
    // RM0383 §6.3.10.
    pub const APB2RSTR_SPI4RST: u32 = 1 << 13;
    pub const APB2RSTR_SPI5RST: u32 = 1 << 20;
    // RM0383 §6.3.12.
    pub const APB2ENR_SPI5EN: u32 = 1 << 20;
    // RM0383 §6.3.16.
    pub const APB2LPENR_SPI5LPEN: u32 = 1 << 20;
}

/// Peripherals with modelled RCC gate and reset bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum PeripheralId {
    /// GPIOA.
    GpioA,
    /// GPIOB.
    GpioB,
    /// GPIOC.
    GpioC,
    /// GPIOD.
    GpioD,
    /// GPIOE.
    GpioE,
    /// GPIOH.
    GpioH,
    /// DMA1 controller.
    Dma1,
    /// DMA2 controller.
    Dma2,
    /// ADC1.
    Adc1,
    Spi1,
    Spi2,
    Spi3,
    Spi4,
    Spi5,
    I2c1,
    I2c2,
    I2c3,
    /// USART1.
    Usart1,
    /// USART2.
    Usart2,
    /// USART6.
    Usart6,
    /// F446 USART3.
    Usart3,
    /// F446 UART4.
    Uart4,
    /// F446 UART5.
    Uart5,
    /// System configuration controller.
    Syscfg,
    /// Pwr peripheral clock and reset line.
    Pwr,
    /// Tim1 peripheral clock and reset line.
    Tim1,
    /// Tim2 peripheral clock and reset line.
    Tim2,
    /// Tim3 peripheral clock and reset line.
    Tim3,
    /// Tim4 peripheral clock and reset line.
    Tim4,
    /// Tim5 peripheral clock and reset line.
    Tim5,
    /// Tim9 peripheral clock and reset line.
    Tim9,
    /// Tim10 peripheral clock and reset line.
    Tim10,
    /// Tim11 peripheral clock and reset line.
    Tim11,
    /// TIM6 reset and gate.
    Tim6,
    /// TIM7 reset and gate.
    Tim7,
    /// TIM8 reset and gate.
    Tim8,
    /// TIM12 reset and gate.
    Tim12,
    /// TIM13 reset and gate.
    Tim13,
    /// TIM14 reset and gate.
    Tim14,
}

impl PeripheralId {
    /// Bus order of modelled reset and gate lines.
    pub(crate) const ADDITIONAL_TIMERS: [Self; 6] = [
        Self::Tim6,
        Self::Tim7,
        Self::Tim8,
        Self::Tim12,
        Self::Tim13,
        Self::Tim14,
    ];
    /// Peripheral gates shared with F411.
    pub const ALL: [Self; 33] = [
        Self::GpioA,
        Self::GpioB,
        Self::GpioC,
        Self::GpioD,
        Self::GpioE,
        Self::GpioH,
        Self::Dma1,
        Self::Dma2,
        Self::Adc1,
        Self::Spi1,
        Self::Spi2,
        Self::Spi3,
        Self::Spi4,
        Self::Spi5,
        Self::I2c1,
        Self::I2c2,
        Self::I2c3,
        Self::Usart1,
        Self::Usart2,
        Self::Usart6,
        Self::Usart3,
        Self::Uart4,
        Self::Uart5,
        Self::Syscfg,
        Self::Pwr,
        Self::Tim1,
        Self::Tim2,
        Self::Tim3,
        Self::Tim4,
        Self::Tim5,
        Self::Tim9,
        Self::Tim10,
        Self::Tim11,
    ];

    /// Model block driven by this RCC line.
    pub const fn block(self) -> PeripheralBlock {
        use crate::{gpio::PortId, usart::UsartId};
        match self {
            Self::GpioA => PeripheralBlock::Gpio(PortId::A),
            Self::GpioB => PeripheralBlock::Gpio(PortId::B),
            Self::GpioC => PeripheralBlock::Gpio(PortId::C),
            Self::GpioD => PeripheralBlock::Gpio(PortId::D),
            Self::GpioE => PeripheralBlock::Gpio(PortId::E),
            Self::GpioH => PeripheralBlock::Gpio(PortId::H),
            Self::Dma1 => PeripheralBlock::Dma(0),
            Self::Dma2 => PeripheralBlock::Dma(1),
            Self::Adc1 => PeripheralBlock::Adc1,
            Self::Spi1 => PeripheralBlock::Spi(crate::spi::SpiId::One),
            Self::Spi2 => PeripheralBlock::Spi(crate::spi::SpiId::Two),
            Self::Spi3 => PeripheralBlock::Spi(crate::spi::SpiId::Three),
            Self::Spi4 => PeripheralBlock::Spi(crate::spi::SpiId::Four),
            Self::Spi5 => PeripheralBlock::Spi(crate::spi::SpiId::Five),
            Self::I2c1 => PeripheralBlock::I2c(crate::i2c::I2cId::One),
            Self::I2c2 => PeripheralBlock::I2c(crate::i2c::I2cId::Two),
            Self::I2c3 => PeripheralBlock::I2c(crate::i2c::I2cId::Three),
            Self::Usart1 => PeripheralBlock::Usart(UsartId::One),
            Self::Usart2 => PeripheralBlock::Usart(UsartId::Two),
            Self::Usart6 => PeripheralBlock::Usart(UsartId::Six),
            Self::Usart3 => PeripheralBlock::Usart(UsartId::Three),
            Self::Uart4 => PeripheralBlock::Usart(UsartId::Four),
            Self::Uart5 => PeripheralBlock::Usart(UsartId::Five),
            Self::Syscfg => PeripheralBlock::Syscfg,
            Self::Pwr => PeripheralBlock::Pwr,
            Self::Tim1 => PeripheralBlock::Tim(crate::tim::TimId::One),
            Self::Tim2 => PeripheralBlock::Tim(crate::tim::TimId::Two),
            Self::Tim3 => PeripheralBlock::Tim(crate::tim::TimId::Three),
            Self::Tim4 => PeripheralBlock::Tim(crate::tim::TimId::Four),
            Self::Tim5 => PeripheralBlock::Tim(crate::tim::TimId::Five),
            Self::Tim9 => PeripheralBlock::Tim(crate::tim::TimId::Nine),
            Self::Tim10 => PeripheralBlock::Tim(crate::tim::TimId::Ten),
            Self::Tim6 => PeripheralBlock::Tim(crate::tim::TimId::Six),
            Self::Tim7 => PeripheralBlock::Tim(crate::tim::TimId::Seven),
            Self::Tim8 => PeripheralBlock::Tim(crate::tim::TimId::Eight),
            Self::Tim12 => PeripheralBlock::Tim(crate::tim::TimId::Twelve),
            Self::Tim13 => PeripheralBlock::Tim(crate::tim::TimId::Thirteen),
            Self::Tim14 => PeripheralBlock::Tim(crate::tim::TimId::Fourteen),
            Self::Tim11 => PeripheralBlock::Tim(crate::tim::TimId::Eleven),
        }
    }
}

/// A model block controlled by an RCC gate and reset line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PeripheralBlock {
    /// DMA controller.
    Dma(usize),
    /// GPIO port.
    Gpio(crate::gpio::PortId),
    Spi(crate::spi::SpiId),
    I2c(crate::i2c::I2cId),
    /// USART instance.
    Usart(crate::usart::UsartId),
    /// System configuration controller.
    Syscfg,
    /// Power control block.
    Pwr,
    /// ADC1.
    Adc1,
    /// Timer block.
    Tim(crate::tim::TimId),
}

/// Additional PLL with the shared M/N fields and dedicated CR control bits.
pub struct AuxPll {
    pub config_offset: u32,
    pub enable: u32,
    pub ready: u32,
}

/// First invalid PLL operating constraint (RM0383 §6.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PllConfigError {
    /// Input oscillator is unavailable.
    SourceUnavailable,
    /// PLLM is outside 2..=63.
    M,
    /// PLLN is outside 50..=432.
    N,
    /// VCO input is outside 1..=2 MHz.
    VcoInput,
    /// VCO output is outside 100..=432 MHz.
    VcoOutput,
    /// SYSCLK output exceeds the chip limit.
    Sysclk,
    /// PLL output divider R is outside 2..=7.
    R,
    /// Auxiliary PLL divider Q is outside 2..=15.
    Q,
}

/// Derived frequencies and APB divisors in HCLK cycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Clocks {
    /// System clock in Hz.
    pub sysclk_hz: u32,
    /// AHB clock in Hz.
    pub hclk_hz: u32,
    /// APB1 clock in Hz.
    pub pclk1_hz: u32,
    /// APB2 clock in Hz.
    pub pclk2_hz: u32,
    /// APB1 divider.
    pub apb1_div: u32,
    /// APB2 divider.
    pub apb2_div: u32,
}

/// Retain the length-prefixed array encoding even for banks larger than 32 words.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Registers<const N: usize>(#[serde(with = "mimop::state::array")] pub [u32; N]);
impl<const N: usize> std::ops::Deref for Registers<N> {
    type Target = [u32];
    fn deref(&self) -> &[u32] {
        &self.0
    }
}
impl<const N: usize> std::ops::DerefMut for Registers<N> {
    fn deref_mut(&mut self) -> &mut [u32] {
        &mut self.0
    }
}

pub(crate) const F411_RESET: Registers<36> = {
    let mut regs = [0; 36];
    regs[0] = 0x83;
    regs[1] = 0x2400_3010;
    regs[reg::AHB1LPENR as usize / 4] = 0x0061_900f;
    regs[reg::AHB2LPENR as usize / 4] = 0x80;
    regs[reg::APB1LPENR as usize / 4] = 0x10e2_c80f;
    regs[reg::APB2LPENR as usize / 4] = 0x0007_7930;
    regs[reg::CSR as usize / 4] = 0x0e00_0000;
    // RM0383 §6.3.20: reset bit 26 is reserved and remains read-only.
    regs[reg::PLLI2SCFGR as usize / 4] = 0x2400_3000;
    Registers(regs)
};

// RM0383 §6.3 register field masks, with SPI4/SPI5 additions from §6.3.10–16.
pub(crate) fn f411_mask(offset: u32) -> u32 {
    match offset {
        reg::CR => 0x050d_00f9,
        reg::PLLCFGR => 0x0f43_7fff,
        reg::CFGR => 0xffff_fcf3,
        reg::CIR => 0x00bf_3f00,
        reg::AHB1RSTR | reg::AHB1ENR => 0x0060_109f,
        reg::AHB2RSTR | reg::AHB2ENR | reg::AHB2LPENR => 0x80,
        reg::APB1RSTR | reg::APB1ENR | reg::APB1LPENR => 0x10e2_c80f,
        reg::APB2RSTR => 0x0007_5931 | bit::APB2RSTR_SPI4RST | bit::APB2RSTR_SPI5RST,
        reg::APB2ENR => 0x0007_7931 | bit::APB2ENR_SPI5EN,
        reg::APB2LPENR => 0x0007_7931 | bit::APB2LPENR_SPI5LPEN,
        reg::AHB1LPENR => 0x0061_909f,
        reg::BDCR => 0x0001_830d,
        reg::CSR => 0x0100_0001,
        reg::SSCGR => 0xcfff_ffff,
        reg::PLLI2SCFGR => 0x7000_7fff,
        reg::DCKCFGR => 1 << 24,
        _ => 0,
    }
}

/// RCC register bank.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct F4Rcc<C: F4Chip> {
    regs: C::RccRegisters,
    hse: Option<u32>,
    lse: bool,
}

impl<C: F4Chip> F4Rcc<C> {
    // HSI restart has zero virtual latency.
    pub(crate) fn wake(&mut self) {
        self.regs[0] = (self.regs[0] & !0x3f0b0000) | 3;
        self.regs[2] &= !15;
    }
    /// Power-on state; `None` leaves HSERDY low.
    pub fn new(hse_hz: Option<u32>) -> Self {
        Self {
            regs: C::RCC_RESET,
            hse: hse_hz,
            lse: true,
        }
    }

    pub fn hse_hz(&self) -> Option<u32> {
        self.hse
    }

    /// Select whether an LSE crystal exists.
    pub fn with_lse(mut self, present: bool) -> Self {
        self.lse = present;
        self.ready();
        self
    }

    /// Read one register or zero for a reserved offset.
    pub(crate) fn inherit(&mut self, old: &Self, cause: mimop_stm32_common::ip::ResetCause) {
        const FLAGS: u32 = 0xfe00_0000;
        self.regs[reg::BDCR as usize / 4] = old.read(reg::BDCR);
        let csr = &mut self.regs[reg::CSR as usize / 4];
        *csr = (*csr & !FLAGS) | (old.read(reg::CSR) & FLAGS) | cause.csr();
    }
    /// Clocks that TIM5 and TIM11 can measure (RM0383 §6.2.11).
    pub(crate) fn measured_hz(&self, signal: u32) -> u32 {
        use crate::tim::signal;
        let ready = |offset, bit, hz| {
            if self.read(offset) & bit != 0 { hz } else { 0 }
        };
        match signal {
            signal::LSE => ready(reg::BDCR, bit::BDCR_LSERDY, 32_768),
            signal::LSI => ready(reg::CSR, bit::CSR_LSIRDY, 32_000),
            signal::HSE_DIV => match self.read(reg::CFGR) >> 16 & 31 {
                // RTCPRE below 2 gives no clock.
                0 | 1 => 0,
                div => ready(reg::CR, bit::CR_HSERDY, self.hse.unwrap_or(0)) / div,
            },
            _ => 0,
        }
    }
    pub(crate) fn force_lsi(&mut self) {
        const LSION_LSIRDY: u32 = 3;
        self.regs[reg::CSR as usize / 4] |= LSION_LSIRDY;
    }
    pub fn read(&self, offset: u32) -> u32 {
        if C::rcc_writable_mask(offset) == 0
            && !matches!(
                offset,
                reg::CR | reg::PLLCFGR | reg::CFGR | reg::CIR | reg::CSR
            )
        {
            return 0;
        }
        self.regs.get((offset / 4) as usize).copied().unwrap_or(0)
    }

    /// Writable-bit mask for a register (RM0383 §6.3).
    pub fn writable_mask(offset: u32) -> u32 {
        C::rcc_writable_mask(offset)
    }

    fn pll_divider(&self, source: u32) -> Option<u32> {
        let cfg = self.regs[reg::PLLCFGR as usize / 4];
        match source {
            2 => Some(2 * ((cfg >> 16 & 3) + 1)),
            // RM0390 RCC_PLLCFGR reserves R=0/1, but an unused R does not prevent PLL_P lock.
            3 => C::pll_r(cfg).filter(|r| (2..=7).contains(r)),
            _ => None,
        }
    }

    /// Write selected byte lanes, recomputing oscillator and SYSCLK status.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let Some(old) = self.regs.get((offset / 4) as usize).copied() else {
            return;
        };
        let cr = self.regs[reg::CR as usize / 4];
        // Reject active PLL configuration writes so readback and derived clocks agree.
        if (offset == reg::PLLCFGR && cr & bit::CR_PLLON != 0)
            || C::AUX_PLL.is_some_and(|pll| offset == pll.config_offset && cr & pll.enable != 0)
            || (offset == reg::PLLI2SCFGR && cr & bit::CR_PLLI2SON != 0)
        {
            return;
        }
        let mut n = merge(old, value, lanes, C::rcc_writable_mask(offset));
        if offset == reg::BDCR {
            if n & 65536 != 0 {
                n = 65536;
            } else if old & 0x300 != 0 {
                n = n & !0x300 | old & 0x300;
            }
        }
        match offset {
            reg::CR => {
                if old & (bit::CR_HSEON) != 0 {
                    n = (n & !(bit::CR_HSEBYP)) | (old & (bit::CR_HSEBYP));
                }
                let src = (self.regs[reg::CFGR as usize / 4] >> 2) & 3;
                let pll = self.pll_divider(src).is_some();
                if src == 0
                    || (pll && self.regs[reg::PLLCFGR as usize / 4] & (bit::PLLCFGR_PLLSRC) == 0)
                {
                    n |= 1;
                }
                if src == 1
                    || (pll && self.regs[reg::PLLCFGR as usize / 4] & (bit::PLLCFGR_PLLSRC) != 0)
                {
                    n |= old & (bit::CR_HSEON);
                }
                if pll {
                    n |= old & (bit::CR_PLLON);
                }
            }
            reg::CFGR => {
                n = (n & !0xc) | (old & 0xc);
                if n & 3 == 3 && self.pll_divider(3).is_none() {
                    n = (n & !3) | (old & 3);
                }
            }
            reg::CIR => {
                // Clear strobes never read back.
                let cleared = (value & lanes) >> 16;
                n = n & C::rcc_writable_mask(reg::CIR) & 0xff00 | old & bit::CIR_CSSF & !cleared;
            }
            reg::CSR => {
                n = (old & !1) | (n & 1);
                if value & lanes & bit::CSR_RMVF != 0 {
                    n &= !(0x7f << 25);
                }
            }
            _ => {}
        }
        self.regs[(offset / 4) as usize] = n;
        self.ready();
    }

    /// A failure of HSE that the clock security system sees (RM0383 §6.2.7).
    pub(crate) fn fail_hse(&mut self) -> bool {
        const WATCHED: u32 = bit::CR_CSSON | bit::CR_HSERDY;
        if self.regs[0] & WATCHED != WATCHED {
            return false;
        }
        let sysclk = self.regs[reg::CFGR as usize / 4] >> 2 & 3;
        let pll = self.regs[reg::PLLCFGR as usize / 4] & bit::PLLCFGR_PLLSRC != 0;
        self.regs[0] &= !bit::CR_HSEON;
        if sysclk == 1 || sysclk != 0 && pll {
            self.regs[0] |= bit::CR_HSION;
            self.regs[reg::CFGR as usize / 4] &= !0xf;
            if sysclk != 1 {
                self.regs[0] &= !(bit::CR_PLLON | bit::CR_PLLI2SON);
            }
        }
        self.regs[reg::CIR as usize / 4] |= bit::CIR_CSSF;
        self.ready();
        true
    }
    /// CSSF holds the NMI and the break input.
    pub(crate) fn clock_failed(&self) -> bool {
        self.regs[reg::CIR as usize / 4] & bit::CIR_CSSF != 0
    }

    fn ready(&mut self) {
        let cr = self.regs[reg::CR as usize / 4];
        let mut n = cr & !((1 << 1) | (bit::CR_HSERDY) | (bit::CR_PLLRDY) | (bit::CR_PLLI2SRDY));
        if cr & 1 != 0 {
            n |= 1 << 1;
        }
        if cr & (bit::CR_HSEON) != 0 && self.hse.is_some() {
            n |= bit::CR_HSERDY;
        }
        let src_ready = if self.regs[reg::PLLCFGR as usize / 4] & (bit::PLLCFGR_PLLSRC) != 0 {
            n & (bit::CR_HSERDY) != 0
        } else {
            n & (1 << 1) != 0
        };
        if cr & (bit::CR_PLLON) != 0 && src_ready && self.pll_config_error().is_none() {
            n |= bit::CR_PLLRDY;
        }
        if cr & (bit::CR_PLLI2SON) != 0 && src_ready && self.plli2s_config_error().is_none() {
            n |= bit::CR_PLLI2SRDY;
        }
        if let Some(pll) = C::AUX_PLL {
            n &= !pll.ready;
            if cr & pll.enable != 0 && src_ready {
                let cfg = self.read(pll.config_offset);
                let m = cfg & 63;
                let mul = (cfg >> 6) & 0x1ff;
                if self.vco_error(m, mul).is_none() && Self::valid_aux_q(pll.config_offset, cfg) {
                    n |= pll.ready;
                }
            }
        }
        self.regs[reg::CR as usize / 4] = n;
        let bd = self.regs[reg::BDCR as usize / 4];
        self.regs[reg::BDCR as usize / 4] =
            (bd & !(1 << 1)) | if bd & 1 != 0 && self.lse { 1 << 1 } else { 0 };
        let csr = self.regs[reg::CSR as usize / 4];
        self.regs[reg::CSR as usize / 4] =
            (csr & !(1 << 1)) | if csr & 1 != 0 { 1 << 1 } else { 0 };
        let sw = self.regs[reg::CFGR as usize / 4] & 3;
        let ready = match sw {
            0 => n & (1 << 1) != 0,
            1 => n & (bit::CR_HSERDY) != 0,
            2 => n & bit::CR_PLLRDY != 0,
            // PLL_R may exceed SYSCLK's ceiling even with a legal PLL_P.
            _ => self.pll_divider(sw).is_some_and(|r| {
                let cfg = self.regs[reg::PLLCFGR as usize / 4];
                n & bit::CR_PLLRDY != 0 && self.pll_output_fits(cfg, r)
            }),
        };
        if ready {
            self.regs[reg::CFGR as usize / 4] =
                (self.regs[reg::CFGR as usize / 4] & !0xc) | (sw << 2);
        }
    }

    pub(crate) fn usb_clock(&self) -> bool {
        let (cfg, ready, div) = if self.read(0x94) & (1 << 27) != 0 {
            let cfg = self.read(0x88);
            (cfg, 1 << 29, 2 * ((cfg >> 16 & 3) + 1))
        } else {
            let cfg = self.read(reg::PLLCFGR);
            (cfg, bit::CR_PLLRDY, cfg >> 24 & 15)
        };
        let m = cfg & 63;
        let n = cfg >> 6 & 511;
        self.read(reg::CR) & ready != 0
            && div >= 2
            && m >= 2
            && u64::from(self.source_hz()) * u64::from(n) == 48_000_000 * u64::from(m * div)
    }
    // RM0383 RCC_CFGR.I2SSRC and RM0390 RCC_DCKCFGR.I2SxSRC.
    pub(crate) fn spdif_ratio(&self) -> (u64, u64) {
        let (cfg, out, ready) = if self.read(0x94) & (1 << 29) != 0 {
            let cfg = self.read(reg::PLLI2SCFGR);
            (cfg, 2 * ((cfg >> 16 & 3) + 1), bit::CR_PLLI2SRDY)
        } else {
            let cfg = self.read(reg::PLLCFGR);
            (cfg, cfg >> 28 & 7, bit::CR_PLLRDY)
        };
        if self.read(reg::CR) & ready == 0 || out < 2 {
            return (0, 0);
        }
        (
            u64::from(self.clocks().hclk_hz) * u64::from((cfg & 63) * out),
            u64::from(self.source_hz()) * u64::from(cfg >> 6 & 511),
        )
    }
    pub(crate) fn sai_ratio(&self, i: usize) -> (u64, u64) {
        let mux = self.read(reg::DCKCFGR);
        let sel = mux >> (20 + 2 * i) & 3;
        let cpu = u64::from(self.clocks().hclk_hz);
        let source = u64::from(self.source_hz());
        let (reg, ready, post) = match sel {
            0 => (0x88, 1 << 29, (mux >> 8 & 31) + 1),
            1 => (reg::PLLI2SCFGR, bit::CR_PLLI2SRDY, (mux & 31) + 1),
            2 => (reg::PLLCFGR, bit::CR_PLLRDY, 1),
            _ if i == 1 => return (cpu, source),
            _ => return mimop_stm32_common::ip::sai::EXTERNAL_CLOCK,
        };
        let cfg = self.read(reg);
        let out = if sel == 2 {
            cfg >> 28 & 7
        } else {
            cfg >> 24 & 15
        };
        if self.read(reg::CR) & ready == 0 || out < 2 {
            return (0, 0);
        }
        (
            cpu * u64::from((cfg & 63) * out * post),
            source * u64::from(cfg >> 6 & 511),
        )
    }
    // None selects I2S_CKIN. A disabled internal source has zero frequency.
    pub(crate) fn i2s_ratio(&self, apb2: bool) -> Option<(u64, u64)> {
        let mux = if C::rcc_writable_mask(reg::CFGR) & (1 << 23) != 0 {
            self.read(reg::CFGR) >> 23 & 1
        } else {
            self.read(reg::DCKCFGR) >> (if apb2 { 27 } else { 25 }) & 3
        };
        let cpu = u64::from(self.clocks().hclk_hz);
        let source = u64::from(self.source_hz());
        let (reg, ready) = match mux {
            0 => (reg::PLLI2SCFGR, bit::CR_PLLI2SRDY),
            1 => return None,
            2 => (reg::PLLCFGR, bit::CR_PLLRDY),
            _ => {
                return Some((
                    cpu,
                    if self.read(reg::CR)
                        & (if self.read(reg::PLLCFGR) & bit::PLLCFGR_PLLSRC == 0 {
                            2
                        } else {
                            1 << 17
                        })
                        != 0
                    {
                        source
                    } else {
                        0
                    },
                ));
            }
        };
        let cfg = self.read(reg);
        let m = u64::from(cfg & 63);
        let n = u64::from(cfg >> 6 & 511);
        let r = u64::from(cfg >> 28 & 7);
        if self.read(reg::CR) & ready == 0 || r < 2 {
            return Some((0, 0));
        }
        Some((cpu * m * r, source * n))
    }

    fn source_hz(&self) -> u32 {
        if self.regs[reg::PLLCFGR as usize / 4] & bit::PLLCFGR_PLLSRC != 0 {
            self.hse.unwrap_or(0)
        } else {
            16_000_000
        }
    }

    fn vco_error(&self, m: u32, n: u32) -> Option<PllConfigError> {
        if !(2..=63).contains(&m) {
            return Some(PllConfigError::M);
        }
        if !(50..=432).contains(&n) {
            return Some(PllConfigError::N);
        }
        let source = self.source_hz() as u64;
        if source == 0 {
            return Some(PllConfigError::SourceUnavailable);
        }
        if source < m as u64 * 1_000_000 || source > m as u64 * 2_000_000 {
            return Some(PllConfigError::VcoInput);
        }
        let vco = source * n as u64;
        if vco < m as u64 * 100_000_000 || vco > m as u64 * 432_000_000 {
            return Some(PllConfigError::VcoOutput);
        }
        None
    }

    fn pll_output_fits(&self, cfg: u32, divisor: u32) -> bool {
        let m = cfg & 63;
        let n = (cfg >> 6) & 0x1ff;
        self.source_hz() as u64 * n as u64 <= m as u64 * divisor as u64 * C::MAX_SYSCLK_HZ as u64
    }

    /// Main PLL configuration error, if any (RM0383 §6.3.2).
    pub fn pll_config_error(&self) -> Option<PllConfigError> {
        let cfg = self.regs[reg::PLLCFGR as usize / 4];
        let m = cfg & 63;
        let n = (cfg >> 6) & 0x1ff;
        if let Some(error) = self.vco_error(m, n) {
            return Some(error);
        }
        let p = 2 * (((cfg >> 16) & 3) + 1);
        if !self.pll_output_fits(cfg, p) {
            Some(PllConfigError::Sysclk)
        } else {
            None
        }
    }

    // RM0390 §§6.3.23–24 reserve Q=0 and Q=1. RM0383 has no PLLI2SQ.
    fn valid_aux_q(offset: u32, cfg: u32) -> bool {
        const Q: u32 = 0xf << 24;
        C::rcc_writable_mask(offset) & Q == 0 || (cfg & Q) >> 24 >= 2
    }

    /// PLLI2S configuration error, if any (RM0383 §6.3.20).
    pub fn plli2s_config_error(&self) -> Option<PllConfigError> {
        let cfg = self.regs[reg::PLLI2SCFGR as usize / 4];
        let m = cfg & 63;
        let n = (cfg >> 6) & 0x1ff;
        if let Some(error) = self.vco_error(m, n) {
            return Some(error);
        }
        if !(2..=7).contains(&((cfg >> 28) & 7)) {
            Some(PllConfigError::R)
        } else if !Self::valid_aux_q(reg::PLLI2SCFGR, cfg) {
            Some(PllConfigError::Q)
        } else {
            None
        }
    }

    /// Frequencies derived from the active ready SWS source.
    pub fn clocks(&self) -> Clocks {
        let config = self.regs[reg::CFGR as usize / 4];
        let pll_config = self.regs[reg::PLLCFGR as usize / 4];
        let pll_source_hz = self.source_hz();
        let pll_m = (pll_config & 63).max(1);
        let pll_n = (pll_config >> 6) & 0x1ff;
        let source = (config >> 2) & 3;
        let sysclk_hz = match (source, self.pll_divider(source)) {
            (1, _) => self.hse.unwrap_or(0),
            (_, Some(divider)) if self.read(reg::CR) & bit::CR_PLLRDY != 0 => {
                ((pll_source_hz as u64 * pll_n as u64) / (pll_m as u64 * divider.max(1) as u64))
                    as u32
            }
            _ => 16_000_000,
        };
        let ahb_prescaler = (config >> 4) & 15;
        let ahb_divider = match ahb_prescaler {
            0..=7 => 1,
            8 => 2,
            9 => 4,
            10 => 8,
            11 => 16,
            12 => 64,
            13 => 128,
            14 => 256,
            _ => 512,
        };
        let apb_divider_for = |x: u32| match x {
            0..=3 => 1,
            4 => 2,
            5 => 4,
            6 => 8,
            _ => 16,
        };
        let apb1_div = apb_divider_for((config >> 10) & 7);
        let apb2_div = apb_divider_for((config >> 13) & 7);
        let hclk_hz = sysclk_hz / ahb_divider;
        Clocks {
            sysclk_hz,
            hclk_hz,
            pclk1_hz: hclk_hz / apb1_div,
            pclk2_hz: hclk_hz / apb2_div,
            apb1_div,
            apb2_div,
        }
    }

    pub(crate) fn gate_bit(id: PeripheralId) -> (usize, u32) {
        match id {
            PeripheralId::GpioA => (0x30 / 4, 0),
            PeripheralId::GpioB => (0x30 / 4, 1),
            PeripheralId::GpioC => (0x30 / 4, 2),
            PeripheralId::GpioD => (0x30 / 4, 3),
            PeripheralId::GpioE => (0x30 / 4, 4),
            PeripheralId::GpioH => (0x30 / 4, 7),
            PeripheralId::Dma1 => (0x30 / 4, 21),
            PeripheralId::Dma2 => (0x30 / 4, 22),
            PeripheralId::Adc1 => (0x44 / 4, 8),
            PeripheralId::Spi1 => (0x44 / 4, 12),
            PeripheralId::Spi2 => (0x40 / 4, 14),
            PeripheralId::Spi3 => (0x40 / 4, 15),
            PeripheralId::Spi4 => (0x44 / 4, 13),
            PeripheralId::Spi5 => (0x44 / 4, 20),
            PeripheralId::I2c1 => (0x40 / 4, 21),
            PeripheralId::I2c2 => (0x40 / 4, 22),
            PeripheralId::I2c3 => (0x40 / 4, 23),
            PeripheralId::Usart2 => (0x40 / 4, 17),
            PeripheralId::Usart3 => (0x40 / 4, 18),
            PeripheralId::Uart4 => (0x40 / 4, 19),
            PeripheralId::Uart5 => (0x40 / 4, 20),
            PeripheralId::Usart1 => (0x44 / 4, 4),
            PeripheralId::Usart6 => (0x44 / 4, 5),
            PeripheralId::Syscfg => (0x44 / 4, 14),
            PeripheralId::Pwr => (0x40 / 4, 28),
            PeripheralId::Tim1 => (0x44 / 4, 0),
            PeripheralId::Tim2 => (0x40 / 4, 0),
            PeripheralId::Tim3 => (0x40 / 4, 1),
            PeripheralId::Tim4 => (0x40 / 4, 2),
            PeripheralId::Tim5 => (0x40 / 4, 3),
            PeripheralId::Tim9 => (0x44 / 4, 16),
            PeripheralId::Tim10 => (0x44 / 4, 17),
            PeripheralId::Tim6 => (64 / 4, 4),
            PeripheralId::Tim7 => (64 / 4, 5),
            PeripheralId::Tim8 => (68 / 4, 1),
            PeripheralId::Tim12 => (64 / 4, 6),
            PeripheralId::Tim13 => (64 / 4, 7),
            PeripheralId::Tim14 => (64 / 4, 8),
            PeripheralId::Tim11 => (0x44 / 4, 18),
        }
    }

    /// Whether the peripheral clock is enabled.
    pub fn clock_enabled(&self, id: PeripheralId) -> bool {
        let (register_index, bit_index) = Self::gate_bit(id);
        self.regs[register_index] & (1 << bit_index) != 0
    }

    /// Whether the peripheral reset line is asserted.
    pub fn in_reset(&self, id: PeripheralId) -> bool {
        let (register_index, bit_index) = Self::gate_bit(id);
        self.regs[register_index - 8] & (1 << bit_index) != 0
    }
}
