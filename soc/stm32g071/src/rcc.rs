//! STM32G0 clock tree and gates (RM0444 RCC chapter).
use mimop_stm32_common::ip::merge;

pub mod reg {
    pub const CR: u32 = 0;
    pub const ICSCR: u32 = 4;
    pub const CFGR: u32 = 8;
    pub const PLLCFGR: u32 = 12;
    pub const CIFR: u32 = 0x1c;
    pub const CICR: u32 = 0x20;
    pub const IOPRSTR: u32 = 0x24;
    pub const AHBRSTR: u32 = 0x28;
    pub const APBRSTR1: u32 = 0x2c;
    pub const APBRSTR2: u32 = 0x30;
    pub const IOPENR: u32 = 0x34;
    pub const AHBENR: u32 = 0x38;
    pub const APBENR1: u32 = 0x3c;
    pub const APBENR2: u32 = 0x40;
    pub const CCIPR: u32 = 0x54;
    pub const BDCR: u32 = 0x5c;
    pub const CSR: u32 = 0x60;
}

const CR_CSSON: u32 = 1 << 19;
/// CSSF in CIFR and CSSC in CICR.
const CSSF: u32 = 1 << 8;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Rcc {
    regs: [u32; 25],
    pub(crate) hse_hz: Option<u32>,
    #[serde(skip)]
    unsupported: Option<&'static str>,
}
impl Rcc {
    /// A failure of HSE that the clock security system sees (RM0444 §5.2.9).
    pub(crate) fn fail_hse(&mut self) -> bool {
        const WATCHED: u32 = CR_CSSON | 1 << 17;
        if self.regs[0] & WATCHED != WATCHED {
            return false;
        }
        let pll = self.regs[3] & 3 == 3;
        let sysclk = self.regs[2] >> 3 & 7;
        self.regs[0] &= !(3 << 16);
        if pll {
            self.regs[0] &= !(3 << 24);
        }
        if sysclk == 1 || sysclk == 2 && pll {
            self.regs[0] |= 5 << 8;
            self.regs[2] &= !63;
        }
        self.regs[reg::CIFR as usize / 4] |= CSSF;
        true
    }
    /// CSSF holds the NMI and the system break.
    pub(crate) fn clock_failed(&self) -> bool {
        self.regs[reg::CIFR as usize / 4] & CSSF != 0
    }
    // HSISYS resumes with no oscillator startup delay.
    pub(crate) fn wake(&mut self) {
        self.regs[0] = (self.regs[0] & !0x030b0000) | 0x500;
        self.regs[2] &= !63;
    }
    pub(crate) fn power_on(&mut self) {
        self.regs[reg::CSR as usize / 4] |= 3 << 26;
    }
    pub fn new(hse_hz: Option<u32>) -> Self {
        let mut regs = [0; 25];
        // RM0444 RCC reset is 0x500; the pinned SVD's 0x63 sets reserved bits.
        regs[0] = 0x500;
        // HSICAL is fixed at 0x40 for deterministic factory calibration.
        regs[1] = 0x0000_4040;
        regs[3] = 0x1000;
        regs[(reg::AHBENR / 4) as usize] = 0x0000_0100;
        regs[0x48 / 4] = 0x0005_1301;
        regs[0x4c / 4] = 0xff7e_4c33;
        regs[0x50 / 4] = 0x0017_d801;
        regs[(reg::CSR / 4) as usize] = (1 << 26) | (1 << 27);
        Self {
            regs,
            hse_hz,
            unsupported: None,
        }
    }
    pub(crate) fn inherit(&mut self, old: &Self, cause: mimop_stm32_common::ip::ResetCause) {
        const FLAGS: u32 = 0xfe00_0000;
        self.regs[reg::BDCR as usize / 4] = old.read(reg::BDCR);
        let csr = &mut self.regs[reg::CSR as usize / 4];
        *csr = (*csr & !FLAGS) | (old.read(reg::CSR) & FLAGS) | cause.csr();
    }
    pub(crate) fn force_lsi(&mut self) {
        const LSION_LSIRDY: u32 = 3;
        self.regs[reg::CSR as usize / 4] |= LSION_LSIRDY;
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs.get((off / 4) as usize).copied().unwrap_or(0)
    }
    pub fn registers(&self) -> [u32; 25] {
        self.regs
    }
    pub fn unsupported(&self) -> Option<&'static str> {
        self.unsupported
    }

    /// Register field masks from the STM32G071 SVD; clock-ready bits stay hardware-owned.
    pub const fn writable_mask(off: u32) -> u32 {
        match off {
            reg::CR => 0x030f_3f00,
            reg::ICSCR => 0x0000_7f00,
            reg::CFGR => 0x7700_7f07,
            reg::PLLCFGR => 0xff3f_7f73,
            0x18 => 0x3b,
            0x20 => 0x33b,
            reg::AHBRSTR | reg::AHBENR => 0x0005_1101,
            reg::IOPRSTR | reg::IOPENR | 0x44 => 0x2f,
            reg::APBRSTR1 => 0xff7e_4033,
            reg::APBENR1 | 0x4c => 0xff7e_4c33,
            reg::APBRSTR2 | reg::APBENR2 | 0x50 => 0x0017_d801,
            0x48 => 0x0005_1301,
            reg::CCIPR => 0xfd7c_fc4f,
            reg::BDCR => 0x0301_837f,
            reg::CSR => 0xfe80_0003,
            _ => 0,
        }
    }
    pub fn write(&mut self, off: u32, value: u32, lanes: u32) {
        let Some(old) = self.regs.get((off / 4) as usize).copied() else {
            return;
        };
        let mask = Self::writable_mask(off);
        let mut next = merge(old, value, lanes, mask);
        if off == reg::CICR {
            self.regs[reg::CIFR as usize / 4] &= !(value & lanes & CSSF);
            return;
        }
        if off == reg::CR {
            // Only a reset or a failure of HSE ends CSSON.
            next |= old & CR_CSSON;
            // RM0444 RCC_CR: an oscillator feeding the PLL that clocks
            // SYSCLK cannot be stopped. (The direct HSISYS/HSE cases are
            // not modelled yet; existing fixtures switch HSI16 off under
            // HSISYS.)
            match (self.regs[2] >> 3 & 7, self.regs[3] & 3) {
                (2, 2) => next |= 1 << 8,
                (2, 3) => next |= 1 << 16,
                _ => {}
            }
            if next & (1 << 8) != 0 {
                next |= 1 << 10
            } else {
                next &= !(1 << 10)
            }
            if next & (1 << 16) != 0 && self.hse_hz.is_some() {
                next |= 1 << 17
            } else {
                next &= !(1 << 17)
            }
            self.regs[0] = next;
            if next & (1 << 24) != 0 && self.pll_hz().is_some() {
                next |= 1 << 25
            } else {
                next &= !(1 << 25)
            }
        }
        if off == reg::PLLCFGR {
            self.regs[3] = next;
            if self.pll_hz().is_some() && self.regs[0] & (1 << 24) != 0 {
                self.regs[0] |= 1 << 25
            } else {
                self.regs[0] &= !(1 << 25)
            }
        }
        if off == reg::CFGR {
            let source = next & 7;
            let ready = match source {
                0 => self.regs[0] & (1 << 10) != 0,
                1 => self.regs[0] & (1 << 17) != 0,
                2 => self.regs[0] & (1 << 25) != 0,
                _ => false,
            };
            if ready {
                next = (next & !(7 << 3)) | source << 3;
            }
        }
        if off == reg::CCIPR && (next >> 12) & 3 == 3 {
            self.unsupported = Some("RCC CCIPR reserved I2C1 kernel clock source");
        }
        if off == reg::BDCR {
            if next & 65536 != 0 {
                next = 65536;
            } else if old & 0x300 != 0 {
                next = next & !0x300 | old & 0x300;
            }
            if next & 1 != 0 { next |= 2 } else { next &= !2 }
        }
        if off == reg::CSR {
            next = (next & !0xfe00_0000) | (old & 0xfe00_0000);
            if next & 1 != 0 {
                next |= 2
            } else {
                next &= !2
            }
            if value & lanes & (1 << 23) != 0 {
                next &= !0xfe80_0000;
            }
        }
        self.regs[(off / 4) as usize] = next;
    }
    // RM0444 RCC_CCIPR.I2C2I2S1SEL selects the SPI1 audio kernel on G071.
    // None selects I2S_CKIN. A disabled internal source has zero frequency.
    pub(crate) fn i2s_ratio(&self) -> Option<(u64, u64)> {
        let cpu = u64::from(self.hclk_hz());
        let cr = self.read(reg::CR);
        match self.read(reg::CCIPR) >> 14 & 3 {
            0 => Some((cpu, u64::from(self.sysclk_hz()))),
            1 => {
                let cfg = self.read(reg::PLLCFGR);
                let p = u64::from(cfg >> 17 & 31) + 1;
                if cr & (1 << 25) == 0 || cfg & (1 << 16) == 0 || p == 1 {
                    return Some((0, 0));
                }
                let m = u64::from(cfg >> 4 & 7) + 1;
                let n = u64::from(cfg >> 8 & 127);
                let source = if cfg & 3 == 2 {
                    16_000_000
                } else {
                    self.hse_hz.unwrap_or(0)
                };
                Some((cpu * m * p, u64::from(source) * n))
            }
            2 => Some((cpu, if cr & (1 << 10) != 0 { 16_000_000 } else { 0 })),
            _ => None,
        }
    }
    fn hsi_hz(&self) -> u32 {
        16_000_000 >> ((self.regs[0] >> 11) & 7)
    }
    pub fn pll_hz(&self) -> Option<u32> {
        let cfg = self.regs[3];
        let input = match cfg & 3 {
            // RM0444 RCC_PLLCFGR.PLLSRC reserves 01.
            2 if self.regs[0] & (1 << 10) != 0 => 16_000_000,
            3 if self.regs[0] & (1 << 17) != 0 => self.hse_hz?,
            _ => return None,
        };
        let m = ((cfg >> 4) & 7) + 1;
        let n = (cfg >> 8) & 0x7f;
        let r = (cfg >> 29) & 7;
        // RM0444 reserves PLLR=000; an enabled output cannot lock on that encoding.
        if cfg & (1 << 28) == 0
            || r == 0
            || !(8..=86).contains(&n)
            || !(2_660_000..=16_000_000).contains(&(input / m))
        {
            return None;
        }
        let vco = (input as u64 * n as u64) / m as u64;
        if !(64_000_000..=344_000_000).contains(&vco) {
            return None;
        }
        let out = vco / (r + 1) as u64;
        (out <= 64_000_000).then_some(out as u32)
    }
    /// PLLQCLK as a ratio to HCLK, with a stopped output at zero.
    pub(crate) fn pllq_ratio(&self) -> (u64, u64) {
        let cfg = self.read(reg::PLLCFGR);
        let q = u64::from(cfg >> 25 & 7) + 1;
        let input = match cfg & 3 {
            2 => 16_000_000,
            _ => self.hse_hz.unwrap_or(0),
        };
        if self.read(reg::CR) & (1 << 25) == 0 || cfg & (1 << 24) == 0 || q == 1 {
            return (0, 1);
        }
        let m = u64::from(cfg >> 4 & 7) + 1;
        let n = u64::from(cfg >> 8 & 127);
        (u64::from(input) * n, u64::from(self.hclk_hz()) * m * q)
    }
    /// Clocks that TIM14, TIM16 and TIM17 can measure (RM0444 §5.2.16).
    pub(crate) fn measured_hz(&self, signal: u32) -> u32 {
        use crate::tim::signal;
        let ready = |off, bit: u32, hz| {
            if self.read(off) & (1 << bit) != 0 {
                hz
            } else {
                0
            }
        };
        let lse = ready(reg::BDCR, 1, 32_768);
        let lsi = ready(reg::CSR, 1, 32_000);
        let hse = ready(reg::CR, 17, self.hse_hz.unwrap_or(0));
        match signal {
            signal::LSE => lse,
            signal::LSI => lsi,
            signal::HSE_DIV => hse / 32,
            signal::RTC_CLK => match self.read(reg::BDCR) >> 8 & 0x83 {
                0x81 => lse,
                0x82 => lsi,
                0x83 => hse / 32,
                _ => 0,
            },
            signal::MCO1 => {
                let cfg = self.read(reg::CFGR);
                (match cfg >> 24 & 7 {
                    1 => self.sysclk_hz(),
                    3 => ready(reg::CR, 10, 16_000_000),
                    4 => hse,
                    5 => self.pll_hz().unwrap_or(0),
                    6 => lsi,
                    7 => lse,
                    _ => 0,
                }) >> (cfg >> 28 & 7)
            }
            _ => 0,
        }
    }
    /// RM0444 CCIPR.I2C1SEL. Zero denotes a stopped kernel clock.
    pub(crate) fn i2c1_kernel_hz(&self) -> u32 {
        match (self.read(reg::CCIPR) >> 12) & 3 {
            0 => self.pclk_hz(),
            1 => self.sysclk_hz(),
            2 if self.read(reg::CR) & (1 << 10) != 0 => 16_000_000,
            _ => 0,
        }
    }
    pub fn sysclk_hz(&self) -> u32 {
        match (self.regs[2] >> 3) & 7 {
            1 => self.hse_hz.unwrap_or(self.hsi_hz()),
            2 => self.pll_hz().unwrap_or(self.hsi_hz()),
            _ => self.hsi_hz(),
        }
    }
    pub fn hclk_hz(&self) -> u32 {
        let hp = (self.regs[2] >> 8) & 15;
        let div = match hp {
            8 => 2,
            9 => 4,
            10 => 8,
            11 => 16,
            12 => 64,
            13 => 128,
            14 => 256,
            15 => 512,
            _ => 1,
        };
        self.sysclk_hz() / div
    }
    pub fn pclk_hz(&self) -> u32 {
        let pp = (self.regs[2] >> 12) & 7;
        self.hclk_hz()
            / match pp {
                4 => 2,
                5 => 4,
                6 => 8,
                7 => 16,
                _ => 1,
            }
    }
    pub fn gate(&self, enable_off: u32, bit: u8) -> bool {
        let reset_off = enable_off - 0x10;
        self.read(enable_off) & (1 << bit) != 0 && self.read(reset_off) & (1 << bit) == 0
    }
}
