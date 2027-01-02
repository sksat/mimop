//! Reset and clock control (RM0008 Rev 21 §7.2–7.3).
//! Ready signals are immediate. HSICAL reads zero because calibration is device-specific.
use crate::merge;
pub mod reg {
    pub const CR: u32 = 0;
    pub const CFGR: u32 = 4;
    pub const CIR: u32 = 8;
    pub const APB2RSTR: u32 = 12;
    pub const APB1RSTR: u32 = 16;
    pub const AHBENR: u32 = 20;
    pub const APB2ENR: u32 = 24;
    pub const APB1ENR: u32 = 28;
    pub const BDCR: u32 = 32;
    pub const CSR: u32 = 36;
}
pub mod bit {
    pub const CR_HSION: u32 = 1 << 0;
    pub const CR_HSIRDY: u32 = 1 << 1;
    pub const CR_HSEON: u32 = 1 << 16;
    pub const CR_HSERDY: u32 = 1 << 17;
    pub const CR_HSEBYP: u32 = 1 << 18;
    pub const CR_PLLON: u32 = 1 << 24;
    pub const CR_PLLRDY: u32 = 1 << 25;
    pub const CSR_LSION: u32 = 1;
    pub const CSR_LSIRDY: u32 = 1 << 1;
    pub const CSR_RMVF: u32 = 1 << 24;
    pub const BDCR_LSEON: u32 = 1;
    pub const BDCR_LSERDY: u32 = 1 << 1;
    pub const CR_CSSON: u32 = 1 << 19;
    pub const CIR_CSSF: u32 = 1 << 7;
    pub const CFGR_PLLSRC: u32 = 1 << 16;
    pub const CFGR_PLLXTPRE: u32 = 1 << 17;
}
use bit::*;
use reg::*;
const HSI: u32 = 8_000_000;
pub(crate) const MAX_PLL_HZ: u64 = 72_000_000;
const PLL_FIELDS: u32 = 0x003f_0000;

/// APB reset and enable bits share positions (RM0008 §7.3.4–8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PeripheralId {
    GpioA,
    GpioB,
    GpioC,
    GpioD,
    GpioE,
    Pwr,
    Afio,
    Spi1,
    Spi2,
    I2c1,
    I2c2,
    Usart1,
    Usart2,
    Usart3,
    Adc1,
    Adc2,
    Tim1,
    Tim2,
    Tim3,
    Tim4,
    Dma1,
}

impl PeripheralId {
    pub const ALL: [Self; 21] = [
        Self::GpioA,
        Self::GpioB,
        Self::GpioC,
        Self::GpioD,
        Self::GpioE,
        Self::Pwr,
        Self::Afio,
        Self::Spi1,
        Self::Spi2,
        Self::I2c1,
        Self::I2c2,
        Self::Usart1,
        Self::Usart2,
        Self::Usart3,
        Self::Adc1,
        Self::Adc2,
        Self::Tim1,
        Self::Tim2,
        Self::Tim3,
        Self::Tim4,
        Self::Dma1,
    ];
    fn gate(self) -> (u32, u32) {
        match self {
            Self::Adc1 => (APB2ENR, 1 << 9),
            Self::Adc2 => (APB2ENR, 1 << 10),
            Self::Tim1 => (APB2ENR, 1 << 11),
            Self::Tim2 => (APB1ENR, 1),
            Self::Tim3 => (APB1ENR, 2),
            Self::Tim4 => (APB1ENR, 4),
            Self::Dma1 => (AHBENR, 1),
            Self::Pwr => (APB1ENR, 1 << 28),
            Self::Afio => (APB2ENR, 1),
            Self::GpioA => (APB2ENR, 1 << 2),
            Self::GpioB => (APB2ENR, 1 << 3),
            Self::GpioC => (APB2ENR, 1 << 4),
            Self::GpioD => (APB2ENR, 1 << 5),
            Self::GpioE => (APB2ENR, 1 << 6),
            Self::Spi1 => (APB2ENR, 1 << 12),
            Self::Spi2 => (APB1ENR, 1 << 14),
            Self::I2c1 => (APB1ENR, 1 << 21),
            Self::I2c2 => (APB1ENR, 1 << 22),
            Self::Usart1 => (APB2ENR, 1 << 14),
            Self::Usart2 => (APB1ENR, 1 << 17),
            Self::Usart3 => (APB1ENR, 1 << 18),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PllConfigError {
    SourceUnavailable,
    Sysclk,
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

/// RCC register bank.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Rcc {
    regs: [u32; 10],
    pub(crate) hse: Option<u32>,
    lse: bool,
}

impl Rcc {
    // Oscillator restart has zero virtual latency.
    pub(crate) fn wake(&mut self) {
        self.regs[0] = (self.regs[0] & !0x030b0000) | 3;
        self.regs[1] &= !15;
    }
    pub fn new(hse_hz: Option<u32>) -> Self {
        Self {
            regs: [0x83, 0, 0, 0, 0, 0x14, 0, 0, 0, 0x0c00_0000],
            hse: hse_hz,
            lse: true,
        }
    }
    pub fn with_lse(mut self, present: bool) -> Self {
        self.lse = present;
        self.ready();
        self
    }
    pub(crate) fn inherit(&mut self, old: &Self, cause: mimop_stm32_common::ip::ResetCause) {
        const FLAGS: u32 = 0xfc00_0000;
        self.regs[reg::BDCR as usize / 4] = old.read(reg::BDCR);
        let csr = &mut self.regs[reg::CSR as usize / 4];
        *csr = (*csr & !FLAGS) | (old.read(reg::CSR) & FLAGS) | cause.csr();
    }
    pub(crate) fn force_lsi(&mut self) {
        const LSION_LSIRDY: u32 = 3;
        self.regs[reg::CSR as usize / 4] |= LSION_LSIRDY;
    }
    pub fn read(&self, offset: u32) -> u32 {
        self.regs.get((offset / 4) as usize).copied().unwrap_or(0)
    }
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            CR => 0x010d_00f9,
            CFGR => 0x077f_fff3,
            CIR => 0x009f_1f00,
            APB2ENR | APB2RSTR => 0x5e7d,
            APB1ENR | APB1RSTR => 0x1ae6_4807,
            AHBENR => 0x55,
            BDCR => 0x18305,
            CSR => CSR_RMVF | CSR_LSION,
            _ => 0,
        }
    }
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let mask = Self::writable_mask(offset);
        if mask == 0 {
            return;
        }
        let old = self.read(offset);
        let mut n = merge(old, value, lanes, mask);
        if offset == BDCR {
            if n & 65536 != 0 {
                n = 65536;
            } else if old & 0x300 != 0 {
                n = n & !0x300 | old & 0x300;
            }
        }
        match offset {
            CR => {
                if old & CR_HSEON != 0 {
                    n = (n & !CR_HSEBYP) | (old & CR_HSEBYP);
                }
                let cfg = self.read(CFGR);
                n |= match (cfg >> 2) & 3 {
                    1 => CR_HSEON,
                    2 => {
                        CR_PLLON
                            | if cfg & CFGR_PLLSRC != 0 {
                                CR_HSEON
                            } else {
                                CR_HSION
                            }
                    }
                    _ => CR_HSION,
                };
            }
            CFGR => {
                if self.read(CR) & CR_PLLON != 0 {
                    n = (n & !PLL_FIELDS) | (old & PLL_FIELDS);
                }
                if n & 3 == 3 {
                    n = (n & !3) | (old & 3);
                }
            }
            CIR => n = (n & 0x1f00) | (old & 0x9f & !((value & lanes) >> 16)),
            CSR => {
                n &= !CSR_RMVF;
                if value & lanes & CSR_RMVF != 0 {
                    n &= !0xfc00_0000;
                }
            }
            _ => {}
        }
        self.regs[offset as usize / 4] = n;
        self.ready();
    }
    /// A failure of HSE that the clock security system sees (RM0008 §7.2.7).
    pub(crate) fn fail_hse(&mut self) -> bool {
        const WATCHED: u32 = CR_CSSON | CR_HSERDY;
        if self.read(CR) & WATCHED != WATCHED {
            return false;
        }
        let cfg = self.read(CFGR);
        let sysclk = cfg >> 2 & 3;
        let pll = sysclk == 2 && cfg & CFGR_PLLSRC != 0;
        let cr = &mut self.regs[CR as usize / 4];
        *cr &= !CR_HSEON;
        if sysclk == 1 || pll {
            *cr |= CR_HSION;
            if pll {
                *cr &= !CR_PLLON;
            }
            self.regs[CFGR as usize / 4] &= !15;
        }
        self.regs[CIR as usize / 4] |= CIR_CSSF;
        self.ready();
        true
    }
    /// CSSF holds the NMI and the break input.
    pub(crate) fn clock_failed(&self) -> bool {
        self.read(CIR) & CIR_CSSF != 0
    }
    pub(crate) fn pll_hz(&self) -> Option<u64> {
        let cfg = self.read(CFGR);
        let mul = ((cfg >> 18 & 15) + 2).min(16);
        let (source, div) = if cfg & CFGR_PLLSRC == 0 {
            (HSI, 2)
        } else {
            (self.hse?, if cfg & CFGR_PLLXTPRE != 0 { 2 } else { 1 })
        };
        Some(u64::from(source) * u64::from(mul) / div)
    }
    pub fn pll_config_error(&self) -> Option<PllConfigError> {
        match self.pll_hz() {
            None => Some(PllConfigError::SourceUnavailable),
            Some(hz) if hz > MAX_PLL_HZ => Some(PllConfigError::Sysclk),
            _ => None,
        }
    }
    // CIR orders the ready sources LSI, LSE, HSI, HSE, PLL (§7.3.3).
    fn ready_flags(&self) -> u32 {
        let cr = self.read(CR);
        ((self.read(CSR) & CSR_LSIRDY) >> 1)
            | (self.read(BDCR) & BDCR_LSERDY)
            | ((cr & CR_HSIRDY) << 1)
            | ((cr & CR_HSERDY) >> 14)
            | ((cr & CR_PLLRDY) >> 21)
    }
    // CIR pairs the five ready flags with enables eight bits higher (RM0008 §7.3.3).
    pub(crate) fn irq_line(&self) -> bool {
        let cir = self.read(CIR);
        cir & (cir >> 8) & 0x1f != 0
    }
    fn ready(&mut self) {
        let previous = self.ready_flags();
        let cfg = self.read(CFGR);
        let mut cr = self.read(CR) & !(CR_HSIRDY | CR_HSERDY | CR_PLLRDY);
        if cr & CR_HSION != 0 {
            cr |= CR_HSIRDY;
        }
        if cr & CR_HSEON != 0 && self.hse.is_some() {
            cr |= CR_HSERDY;
        }
        let input = if cfg & CFGR_PLLSRC != 0 {
            CR_HSERDY
        } else {
            CR_HSIRDY
        };
        // Model lock whenever the input is ready, even outside the rated range.
        if cr & CR_PLLON != 0 && cr & input != 0 {
            cr |= CR_PLLRDY;
        }
        let sw = cfg & 3;
        let requested = match sw {
            0 => CR_HSIRDY,
            1 => CR_HSERDY,
            2 => CR_PLLRDY,
            _ => 0,
        };
        if cr & requested != 0 {
            self.regs[CFGR as usize / 4] = (cfg & !12) | (sw << 2);
        }
        self.regs[CR as usize / 4] = cr;
        let bd = self.read(BDCR);
        self.regs[BDCR as usize / 4] =
            (bd & !BDCR_LSERDY) | if self.lse { (bd & 1) << 1 } else { 0 };
        let csr = self.read(CSR);
        self.regs[CSR as usize / 4] = (csr & !CSR_LSIRDY) | ((csr & 1) << 1);
        let rising = self.ready_flags() & !previous;
        self.regs[CIR as usize / 4] |= rising & (self.read(CIR) >> 8);
    }
    pub fn clocks(&self) -> Clocks {
        let config = self.read(CFGR);
        let sysclk_hz = match (config >> 2) & 3 {
            1 => self.hse.unwrap_or(0),
            2 => self.pll_hz().unwrap_or(0) as u32,
            _ => HSI,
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
        let apb1_div = apb_divider_for((config >> 8) & 7);
        let apb2_div = apb_divider_for((config >> 11) & 7);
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
    pub fn clock_enabled(&self, id: PeripheralId) -> bool {
        let (reg, bit) = id.gate();
        self.read(reg) & bit != 0
    }
    pub fn in_reset(&self, id: PeripheralId) -> bool {
        let (reg, bit) = id.gate();
        reg != AHBENR && self.read(if reg == APB2ENR { APB2RSTR } else { APB1RSTR }) & bit != 0
    }
}
