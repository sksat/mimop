//! Clock sources and bus dividers (RM0351 Rev 9 §6.2, §6.4).
//! Startup uses fixed HCLK deadlines for reproducible polling, independent of analog conditions.
//! An external MCO is already running at HSEON.
//! MSIPLLEN without LSERDY halts. Losing
//! LSE cancels trimming. Calibration has no effect on the nominal rate.
//! STOPWUCK selects the restart source. HSIASFS is storage only.
use crate::usart::UsartId;
use mimop::time::Tick;
use mimop_stm32_common::ip::merge;
pub mod reg {
    pub const CR: u32 = 0x0;
    pub const ICSCR: u32 = 0x4;
    pub const CFGR: u32 = 0x8;
    pub const PLLCFGR: u32 = 0xc;
    pub const PLLSAI1CFGR: u32 = 0x10;
    pub const PLLSAI2CFGR: u32 = 0x14;
    pub const CIER: u32 = 0x18;
    pub const CIFR: u32 = 0x1c;
    pub const CICR: u32 = 0x20;
    pub const AHB1RSTR: u32 = 0x28;
    pub const AHB2RSTR: u32 = 0x2c;
    pub const AHB3RSTR: u32 = 0x30;
    pub const APB1RSTR1: u32 = 0x38;
    pub const APB1RSTR2: u32 = 0x3c;
    pub const APB2RSTR: u32 = 0x40;
    pub const AHB1ENR: u32 = 0x48;
    pub const AHB2ENR: u32 = 0x4c;
    pub const AHB3ENR: u32 = 0x50;
    pub const APB1ENR1: u32 = 0x58;
    pub const APB1ENR2: u32 = 0x5c;
    pub const APB2ENR: u32 = 0x60;
    pub const AHB1SMENR: u32 = 0x68;
    pub const AHB2SMENR: u32 = 0x6c;
    pub const AHB3SMENR: u32 = 0x70;
    pub const APB1SMENR1: u32 = 0x78;
    pub const APB1SMENR2: u32 = 0x7c;
    pub const APB2SMENR: u32 = 0x80;
    pub const CCIPR: u32 = 0x88;
    pub const BDCR: u32 = 0x90;
    pub const CSR: u32 = 0x94;
}
use reg::*;
#[doc(hidden)]
pub fn writable(off: u32) -> u32 {
    match off {
        CR => 0x150d0bfd,
        ICSCR => 0x7f00ff00,
        CFGR => 0x7700bff3,
        PLLCFGR => 0xff73_7f73,
        PLLSAI1CFGR => 0xff737f00,
        PLLSAI2CFGR => 0xff037f00,
        CIER => 0x000006ff,
        CICR => 0x000007ff,
        AHB1RSTR => 0x00011103,
        AHB2RSTR => 0x000771ff,
        AHB3RSTR => 0x00000101,
        APB1RSTR1 => 0xf7fec23f,
        APB1RSTR2 => 0x00000027,
        APB2RSTR => 0x01677c01,
        AHB1ENR => 0x00011103,
        AHB2ENR => 0x000771ff,
        AHB3ENR => 0x00000101,
        APB1ENR1 => 0xf7fece3f,
        APB1ENR2 => 0x00000027,
        APB2ENR => 0x01677c81,
        AHB1SMENR => 0x00011303,
        AHB2SMENR => 0x000773ff,
        AHB3SMENR => 0x00000101,
        APB1SMENR1 => 0xf6fece3f,
        APB1SMENR2 => 0x00000027,
        APB2SMENR => 0x01677c01,
        CCIPR => 0xffffffff,
        BDCR => 0x0301833d,
        CSR => 0x00000f01,
        _ => 0,
    }
}
const MSI: [u32; 12] = [
    100000, 200000, 400000, 800000, 1000000, 2000000, 4000000, 8000000, 16000000, 24000000,
    32000000, 48000000,
];
pub mod bit {
    pub const MSION: u32 = 1 << 0;
    pub const MSIRDY: u32 = 1 << 1;
    pub const MSIPLLEN: u32 = 1 << 2;
    pub const MSIRGSEL: u32 = 1 << 3;
    pub const HSION: u32 = 1 << 8;
    pub const HSIKERON: u32 = 1 << 9;
    pub const HSIRDY: u32 = 1 << 10;
    pub const STOPWUCK: u32 = 1 << 15;
    pub const HSEON: u32 = 1 << 16;
    pub const CSSON: u32 = 1 << 19;
    pub const CSSF: u32 = 1 << 8;
    pub const PLLSAI1RDY: u32 = 1 << 27;
    pub const PLLSAI2RDY: u32 = 1 << 29;
    pub const HSERDY: u32 = 1 << 17;
    pub const PLLON: u32 = 1 << 24;
    pub const PLLRDY: u32 = 1 << 25;
    pub const PLLSAI1ON: u32 = 1 << 26;
    pub const PLLSAI2ON: u32 = 1 << 28;
    pub const LSION: u32 = 1 << 0;
    pub const LSIRDY: u32 = 1 << 1;
    pub const LSEON: u32 = 1 << 0;
    pub const LSERDY: u32 = 1 << 1;
    pub const MSIRDYF: u32 = 1 << 2;
    pub const HSIRDYF: u32 = 1 << 3;
    pub const LSIRDYF: u32 = 1;
    pub const LSERDYF: u32 = 1 << 1;
    pub const HSERDYF: u32 = 1 << 4;
    pub const PLLRDYF: u32 = 1 << 5;
    pub const PLLSAI1RDYF: u32 = 1 << 6;
    pub const PLLSAI2RDYF: u32 = 1 << 7;
    pub const RMVF: u32 = 1 << 23;

    pub const SW: u32 = 3;
    pub const SWS: u32 = 3 << 2;
    pub const HPRE: u32 = 15 << 4;
    pub const PPRE1: u32 = 7 << 8;
    pub const PPRE2: u32 = 7 << 11;
    pub const MSIRANGE: u32 = 15 << 4;
    pub const MSISRANGE: u32 = 15 << 8;
    pub const PLLSRC: u32 = 3;
    pub const PLLM: u32 = 7 << 4;
    pub const PLLN: u32 = 127 << 8;
    pub const PLLP: u32 = 1 << 17;
    pub const PLLQ: u32 = 3 << 21;
    pub const PLLR: u32 = 3 << 25;
    pub const PLLPEN: u32 = 1 << 16;
    pub const PLLQEN: u32 = 1 << 20;
    pub const PLLREN: u32 = 1 << 24;
    pub const PLLPDIV: u32 = 31 << 27;
    pub const USARTSEL: [u32; 6] = [3, 3 << 2, 3 << 4, 3 << 10, 3 << 6, 3 << 8];
    pub const PWREN: u8 = 28;
    pub const SYSCFGEN: u8 = 0;
}
use bit::*;
fn field(word: u32, mask: u32) -> u32 {
    (word & mask) >> mask.trailing_zeros()
}
const RESET_TO_ENABLE: u32 = AHB1ENR - AHB1RSTR;
const SOURCES: [(u32, u32, u64); 7] = [
    (CR, MSIRDY, 4),
    (CR, HSIRDY, 8),
    (CSR, LSIRDY, 8),
    (BDCR, LSERDY, 64),
    (CR, PLLRDY, 32),
    (CR, PLLSAI1RDY, 32),
    (CR, PLLSAI2RDY, 32),
];

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Rcc {
    #[serde(with = "mimop::state::array")]
    regs: [u32; 38],
    pub(crate) lse_present: bool,
    pub(crate) hse_hz: Option<u32>,
    now: Tick,
    due: [Option<Tick>; 7],
    #[serde(skip)]
    unsupported: Option<&'static str>,
}
impl Rcc {
    pub fn new(lse_present: bool) -> Self {
        let mut regs = [0; 38];
        for &(addr, v) in crate::lenient_reset_values::RESET_VALUES {
            let offset = addr.wrapping_sub(crate::memory_map::RCC_BASE);
            if offset <= CSR {
                regs[offset as usize / 4] = v;
            }
        }
        Self {
            regs,
            lse_present,
            hse_hz: None,
            now: Tick(0),
            due: [None; 7],
            unsupported: None,
        }
    }
    pub(crate) fn inherit(&mut self, old: &Self, cause: mimop_stm32_common::ip::ResetCause) {
        const FLAGS: u32 = 0xff00_0000;
        self.regs[reg::BDCR as usize / 4] = old.read(reg::BDCR);
        let csr = &mut self.regs[reg::CSR as usize / 4];
        *csr = (*csr & !FLAGS) | (old.read(reg::CSR) & FLAGS) | cause.csr();
    }
    pub(crate) fn power_on_flags(&mut self) {
        *self.word(reg::CSR) |= 3 << 26;
    }
    pub(crate) fn force_lsi(&mut self) {
        const LSION_LSIRDY: u32 = 3;
        self.regs[reg::CSR as usize / 4] |= LSION_LSIRDY;
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs.get(off as usize / 4).copied().unwrap_or(0)
    }
    fn word(&mut self, off: u32) -> &mut u32 {
        &mut self.regs[off as usize / 4]
    }
    pub fn unsupported(&self) -> Option<&'static str> {
        self.unsupported
    }
    pub(crate) fn take_error(&mut self) -> Option<&'static str> {
        self.unsupported.take()
    }
    /// Clocks that TIM2 and TIM15 to TIM17 can measure (RM0351 §6.2.15).
    pub(crate) fn measured_hz(&self, signal: u32) -> u32 {
        use crate::tim::signal;
        let ready = |off, bit, hz| if self.read(off) & bit != 0 { hz } else { 0 };
        let lse = ready(BDCR, LSERDY, 32_768);
        let lsi = ready(CSR, LSIRDY, 32_000);
        let msi = ready(CR, MSIRDY, self.msi_hz());
        let hse = ready(CR, HSERDY, self.hse_hz.unwrap_or(0));
        match signal {
            signal::LSE => lse,
            signal::LSI => lsi,
            signal::MSI => msi,
            // RM0351 TIM16_OR1. HSE/32 comes out of the RTC clock selection.
            signal::HSE_DIV if self.read(BDCR) & 0x8300 == 0x8300 => hse / 32,
            signal::MCO1 => {
                let cfg = self.read(CFGR);
                (match cfg >> 24 & 7 {
                    1 => self.sysclk_hz(),
                    2 => msi,
                    3 => ready(CR, HSIRDY, 16_000_000),
                    4 => hse,
                    5 => ready(CR, PLLRDY, self.pll_hz().unwrap_or(0)),
                    6 => lsi,
                    7 => lse,
                    _ => 0,
                }) >> (cfg >> 28 & 7)
            }
            _ => 0,
        }
    }
    fn range(&self) -> usize {
        let cr = self.read(CR);
        (if cr & MSIRGSEL != 0 {
            field(cr, MSIRANGE)
        } else {
            field(self.read(CSR), MSISRANGE)
        }) as usize
    }
    pub fn msi_hz(&self) -> u32 {
        MSI.get(self.range()).copied().unwrap_or(0)
    }
    fn vco(&self, off: u32) -> Option<(u64, u64)> {
        let cfg = self.read(PLLCFGR);
        let input = match cfg & PLLSRC {
            1 => self.msi_hz(),
            2 => 16_000_000,
            3 => self.hse_hz?,
            _ => return None,
        };
        let m = field(cfg, PLLM) + 1;
        let n = field(self.read(off), PLLN);
        let min_input = if off == PLLCFGR { 2_660_000 } else { 4_000_000 };
        if !(8..=86).contains(&n) || !(min_input * m..=16_000_000 * m).contains(&input) {
            return None;
        }
        let numerator = u64::from(input) * u64::from(n);
        let m = u64::from(m);
        (64_000_000 * m..=344_000_000 * m)
            .contains(&numerator)
            .then_some((numerator, m))
    }
    pub(crate) fn adc_source(&self) -> Option<(u64, u64)> {
        match self.read(CCIPR) >> 28 & 3 {
            1 if self.read(CR) & PLLSAI1RDY != 0 => self.output_ratio(PLLSAI1CFGR, PLLREN),
            2 if self.read(CR) & PLLSAI2RDY != 0 => self.output_ratio(PLLSAI2CFGR, PLLREN),
            3 => Some((u64::from(self.sysclk_hz()), 1)),
            _ => None,
        }
    }
    pub fn pll_hz(&self) -> Option<u32> {
        self.output(PLLCFGR, PLLREN)
    }
    pub fn pll_q_hz(&self) -> Option<u32> {
        self.output(PLLCFGR, PLLQEN)
    }
    pub(crate) fn sai_ratio(&self, i: usize) -> (u64, u64) {
        let (cfg, ready) = match self.read(CCIPR) >> (22 + i * 2) & 3 {
            0 => (PLLSAI1CFGR, PLLSAI1RDY),
            1 => (PLLSAI2CFGR, PLLSAI2RDY),
            2 => (PLLCFGR, PLLRDY),
            _ => return mimop_stm32_common::ip::sai::EXTERNAL_CLOCK,
        };
        if self.read(CR) & ready != 0
            && let Some((n, d)) = self.output_ratio(cfg, PLLPEN)
        {
            return (u64::from(self.hclk_hz()) * d, n);
        }
        (0, 0)
    }
    pub fn pll_p_hz(&self) -> Option<u32> {
        self.output(PLLCFGR, PLLPEN)
    }
    pub fn pllsai1_hz(&self) -> Option<u32> {
        self.output(PLLSAI1CFGR, PLLREN)
    }
    pub fn pllsai2_hz(&self) -> Option<u32> {
        self.output(PLLSAI2CFGR, PLLREN)
    }
    pub fn pllsai1_p_hz(&self) -> Option<u32> {
        self.output(PLLSAI1CFGR, PLLPEN)
    }
    pub fn pllsai2_p_hz(&self) -> Option<u32> {
        self.output(PLLSAI2CFGR, PLLPEN)
    }
    pub fn pllsai1_q_hz(&self) -> Option<u32> {
        self.output(PLLSAI1CFGR, PLLQEN)
    }
    fn output(&self, off: u32, enable: u32) -> Option<u32> {
        self.output_ratio(off, enable)
            .map(|(num, den)| (num / den) as u32)
    }
    fn output_ratio(&self, off: u32, enable: u32) -> Option<(u64, u64)> {
        let cfg = self.read(off);
        let div = if enable == PLLPEN {
            let pdiv = if off == PLLCFGR {
                field(cfg, PLLPDIV)
            } else {
                0
            };
            match pdiv {
                0 if cfg & PLLP == 0 => 7,
                0 => 17,
                1 => return None,
                divider => divider,
            }
        } else {
            2 * (field(cfg, if enable == PLLQEN { PLLQ } else { PLLR }) + 1)
        };
        let (num, den) = self.vco(off)?;
        (cfg & enable != 0).then_some((num, den * u64::from(div)))
    }
    pub fn sysclk_hz(&self) -> u32 {
        match field(self.read(CFGR), SWS) {
            0 => self.msi_hz(),
            1 => 16_000_000,
            2 => self.hse_hz.unwrap_or(0),
            3 => self.pll_hz().unwrap_or(0),
            _ => 0,
        }
    }
    pub fn hclk_hz(&self) -> u32 {
        self.sysclk_hz()
            >> [0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 6, 7, 8, 9]
                [(field(self.read(CFGR), HPRE)) as usize]
    }
    fn pclk(&self, mask: u32) -> u32 {
        self.hclk_hz() >> field(self.read(CFGR), mask).saturating_sub(3)
    }
    pub fn pclk1_hz(&self) -> u32 {
        self.pclk(PPRE1)
    }
    pub fn pclk2_hz(&self) -> u32 {
        self.pclk(PPRE2)
    }
    pub(crate) fn timer_divider(&self) -> u64 {
        1 << field(self.read(CFGR), PPRE1).saturating_sub(4)
    }
    pub(crate) fn apb2_timer_divider(&self) -> u64 {
        1 << field(self.read(CFGR), PPRE2).saturating_sub(4)
    }
    pub(crate) fn stop_kernel_available(&self, id: UsartId) -> bool {
        match field(self.read(CCIPR), USARTSEL[id.index()]) {
            2 => true,
            3 => self.lse_present && self.read(BDCR) & LSEON != 0,
            _ => false,
        }
    }
    pub(crate) fn stop_kernel(&self, id: UsartId) -> u32 {
        match field(self.read(CCIPR), USARTSEL[id.index()]) {
            2 => 16_000_000,
            3 => self.kernel_hz(id),
            _ => 0,
        }
    }
    pub(crate) fn stop_deadline(&self) -> Option<Tick> {
        self.due
            .iter()
            .zip(SOURCES)
            .filter_map(|(&due, (off, _, _))| due.filter(|_| matches!(off, BDCR | CSR)))
            .min()
    }
    pub(crate) fn skip_stop(&mut self, now: Tick) {
        for (due, (off, _, _)) in self.due.iter_mut().zip(SOURCES) {
            if !matches!(off, BDCR | CSR)
                && let Some(t) = due
            {
                t.0 = t.0.saturating_add(now.0 - self.now.0);
            }
        }
        self.sync(now);
    }
    /// A failure of HSE that the clock security system sees (RM0351 §6.2.10).
    pub(crate) fn fail_hse(&mut self) -> bool {
        const WATCHED: u32 = CSSON | HSERDY;
        if self.read(CR) & WATCHED != WATCHED {
            return false;
        }
        let pll = field(self.read(CFGR), SWS) == 3 && self.read(PLLCFGR) & PLLSRC == 3;
        *self.word(CR) &= !(HSEON | HSERDY);
        if pll {
            *self.word(CR) &= !(PLLON | PLLRDY);
        }
        if pll || field(self.read(CFGR), SWS) == 2 {
            let hsi = self.read(CFGR) & STOPWUCK != 0;
            *self.word(CR) |= if hsi { HSION | HSIRDY } else { MSION | MSIRDY };
            let source = u32::from(hsi);
            *self.word(CFGR) = self.read(CFGR) & !(SW | SWS) | source | source << 2;
        }
        *self.word(CIFR) |= CSSF;
        self.update();
        true
    }
    /// CSSF holds the NMI and the system break.
    pub(crate) fn clock_failed(&self) -> bool {
        self.read(CIFR) & CSSF != 0
    }
    pub(crate) fn wake(&mut self) {
        let hsi = self.read(CFGR) & STOPWUCK != 0;
        let cr = self.word(CR);
        *cr &= !(PLLON
            | PLLRDY
            | PLLSAI1ON
            | PLLSAI1RDY
            | PLLSAI2ON
            | PLLSAI2RDY
            | HSEON
            | HSERDY
            | HSION
            | HSIRDY
            | MSION
            | MSIRDY);
        if hsi {
            *cr |= HSION;
        } else {
            *cr |= MSION | MSIRDY;
        }
        if hsi || *cr & HSIKERON != 0 {
            *cr |= HSIRDY;
        }
        for (due, (off, _, _)) in self.due.iter_mut().zip(SOURCES) {
            if off == CR {
                *due = None;
            }
        }
        *self.word(CFGR) = self.read(CFGR) & !(SW | SWS) | u32::from(hsi);
        self.update();
    }
    pub(crate) fn apb_divider(&self, en: u32) -> u32 {
        let mask = if en == APB2ENR { PPRE2 } else { PPRE1 };
        1 << field(self.read(CFGR), mask).saturating_sub(3)
    }
    pub(crate) fn i2c_kernel_hz(&self, id: crate::i2c::I2cId) -> u32 {
        match (self.read(CCIPR) >> (12 + 2 * id.index())) & 3 {
            0 => self.pclk1_hz(),
            1 => self.sysclk_hz(),
            2 if self.read(CR) & HSIRDY != 0 => 16_000_000,
            _ => 0,
        }
    }
    pub fn kernel_hz(&self, id: UsartId) -> u32 {
        let sel = field(self.read(CCIPR), USARTSEL[id.index()]);
        match sel {
            0 if id == UsartId::Usart1 => self.pclk2_hz(),
            0 => self.pclk1_hz(),
            1 => self.sysclk_hz(),
            2 if self.read(CR) & HSIRDY != 0 => 16_000_000,
            3 if self.read(BDCR) & LSERDY != 0 => 32768,
            _ => 0,
        }
    }
    pub fn gate(&self, en: u32, bit: u8) -> bool {
        self.read(en) & !self.read(en - RESET_TO_ENABLE) & (1 << bit) != 0
    }
    pub fn write(&mut self, off: u32, value: u32, lanes: u32) {
        if off > CSR || !off.is_multiple_of(4) {
            return;
        }
        let old = self.read(off);
        let mut next = merge(old, value, lanes, writable(off));
        if off == BDCR {
            if next & 65536 != 0 {
                next = 65536;
            } else if old & 0x300 != 0 {
                next = next & !0x300 | old & 0x300;
            }
        }
        let cfg = self.read(PLLCFGR);
        let active = field(self.read(CFGR), SWS);
        match off {
            CR => {
                if old & (MSION | MSIRDY) == MSION && (old ^ next) & MSIRANGE != 0 {
                    self.unsupported = Some("STM32L476 MSIRANGE change before MSIRDY");
                    return;
                }
                if active == 0 || old & (PLLON | PLLSAI1ON | PLLSAI2ON) != 0 && cfg & PLLSRC == 1 {
                    next |= MSION;
                }
                if active == 1 || old & (PLLON | PLLSAI1ON | PLLSAI2ON) != 0 && cfg & PLLSRC == 2 {
                    next |= HSION;
                }
                if active == 2 || old & (PLLON | PLLSAI1ON | PLLSAI2ON) != 0 && cfg & PLLSRC == 3 {
                    next |= HSEON;
                }
                if active == 3 {
                    next |= PLLON;
                }
                // Only a reset or a failure of HSE ends CSSON.
                next |= old & CSSON;
                if next & MSIPLLEN != 0 && self.read(BDCR) & LSERDY == 0 {
                    self.unsupported = Some("STM32L476 MSIPLLEN requires LSERDY");
                    return;
                }
            }
            PLLCFGR if self.read(CR) & PLLON != 0 => {
                // RM0351 RCC_PLLCFGR locks the dividers, but firmware may gate
                // individual outputs after lock. SYSCLK must retain its source.
                next = merge(old, value, lanes, PLLPEN | PLLQEN | PLLREN);
                if active == 3 {
                    next |= PLLREN;
                }
            }
            PLLCFGR if self.read(CR) & (PLLSAI1ON | PLLSAI2ON) != 0 => {
                next = merge(next, old, !0, PLLSRC | PLLM)
            }
            PLLSAI1CFGR | PLLSAI2CFGR
                if self.read(CR)
                    & (if off == PLLSAI1CFGR {
                        PLLSAI1ON
                    } else {
                        PLLSAI2ON
                    })
                    != 0 =>
            {
                next = merge(old, next, !0, PLLPEN | PLLQEN | PLLREN);
            }
            CSR if !(4..=7).contains(&field(next, MSISRANGE)) => {
                self.unsupported = Some("STM32L476 MSISRANGE must be 4..=7");
                return;
            }
            CSR if value & lanes & RMVF != 0 => next &= RMVF - 1,
            CICR => {
                *self.word(CIFR) &= !(value & lanes);
                return;
            }
            _ => {}
        }
        *self.word(off) = next;
        if self.range() >= MSI.len() {
            self.unsupported = Some("STM32L476 reserved MSI range");
        } else if self.read(CR) & PLLON != 0 && self.vco(PLLCFGR).is_none() && cfg & PLLSRC != 3 {
            self.unsupported = Some("STM32L476 invalid PLL source, divider or VCO frequency");
        }
        if let Some(error) = self.sai_error() {
            self.unsupported = Some(error);
        }
        if self.unsupported.is_some() {
            *self.word(off) = old;
            return;
        }
        self.update();
    }
    fn sai_error(&self) -> Option<&'static str> {
        [
            (
                PLLSAI1ON,
                PLLSAI1CFGR,
                "STM32L476 invalid PLLSAI1 input or VCO",
            ),
            (
                PLLSAI2ON,
                PLLSAI2CFGR,
                "STM32L476 invalid PLLSAI2 input or VCO",
            ),
        ]
        .into_iter()
        .find_map(|(on, off, msg)| {
            (self.read(CR) & on != 0 && self.vco(off).is_none()).then_some(msg)
        })
    }
    pub(crate) fn stop_sai(&mut self) {
        *self.word(CR) &= !(PLLSAI1ON | PLLSAI1RDY | PLLSAI2ON | PLLSAI2RDY);
        self.due[5..].fill(None);
    }
    fn source_ready(&self, source: u32) -> bool {
        match source {
            0 => self.read(CR) & MSIRDY != 0,
            1 => self.read(CR) & HSIRDY != 0,
            2 => self.read(CR) & HSERDY != 0,
            3 => self.read(CR) & PLLRDY != 0 && self.pll_hz().is_some(),
            _ => false,
        }
    }
    fn requested(&self, index: usize) -> bool {
        let cr = self.read(CR);
        match index {
            0 => cr & MSION != 0,
            1 => cr & (HSION | HSIKERON) != 0,
            2 => self.read(CSR) & LSION != 0,
            3 => self.lse_present && self.read(BDCR) & LSEON != 0,
            _ => {
                cr & [PLLON, PLLSAI1ON, PLLSAI2ON][index - 4] != 0
                    && match self.read(PLLCFGR) & PLLSRC {
                        1 => cr & MSIRDY != 0,
                        2 => cr & HSIRDY != 0,
                        3 => cr & HSERDY != 0,
                        _ => false,
                    }
            }
        }
    }
    fn update(&mut self) {
        if self.hse_hz.is_some() && self.read(CR) & HSEON != 0 {
            if self.read(CR) & HSERDY == 0 {
                *self.word(CIFR) |= HSERDYF;
            }
            *self.word(CR) |= HSERDY;
        } else {
            *self.word(CR) &= !HSERDY;
        }
        for (i, (off, flag, delay)) in SOURCES.into_iter().enumerate() {
            if !self.requested(i) {
                *self.word(off) &= !flag;
                self.due[i] = None;
            } else if self.read(off) & flag == 0 && self.due[i].is_none() {
                self.due[i] = self.now.0.checked_add(delay).map(Tick);
            }
        }
        if self.read(BDCR) & LSERDY == 0 {
            *self.word(CR) &= !MSIPLLEN;
        }
        let sw = self.read(CFGR) & SW;
        if self.source_ready(sw) {
            *self.word(CFGR) = self.read(CFGR) & !SWS | sw << SWS.trailing_zeros();
        }
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.due.iter().flatten().copied().min()
    }
    pub fn sync(&mut self, now: Tick) {
        while let Some(t) = self.next_event().filter(|&t| t <= now) {
            self.now = t;
            for (i, (off, flag, _)) in SOURCES.into_iter().enumerate() {
                if self.due[i] == Some(t) {
                    self.due[i] = None;
                    *self.word(off) |= flag;
                    *self.word(CIFR) |= [
                        MSIRDYF,
                        HSIRDYF,
                        LSIRDYF,
                        LSERDYF,
                        PLLRDYF,
                        PLLSAI1RDYF,
                        PLLSAI2RDYF,
                    ][i];
                }
            }
            self.update();
        }
        self.now = now;
    }
    pub(crate) fn valid(&self, now: Tick) -> bool {
        let reset = Self::new(self.lse_present);
        let cr = self.read(CR);
        self.now == now
            && self.regs.iter().enumerate().all(|(i, &word)| {
                let off = i as u32 * 4;
                let hardware = match off {
                    CR => MSIRDY | HSIRDY | HSERDY | PLLRDY | PLLSAI1RDY | PLLSAI2RDY,
                    CFGR => SWS,
                    BDCR => LSERDY,
                    CSR => 0xff00_0000 | LSIRDY,
                    CIFR => {
                        MSIRDYF
                            | HSIRDYF
                            | HSERDYF
                            | LSIRDYF
                            | LSERDYF
                            | PLLRDYF
                            | PLLSAI1RDYF
                            | PLLSAI2RDYF
                    }
                    CICR => return word == 0,
                    _ => 0,
                };
                (word ^ reset.regs[i]) & !(writable(off) | hardware) == 0
            })
            && self.source_ready(field(self.read(CFGR), SWS))
            && (cr & MSIPLLEN == 0 || self.read(BDCR) & LSERDY != 0)
            && (cr & PLLON == 0 || self.read(PLLCFGR) & PLLSRC == 3 || self.vco(PLLCFGR).is_some())
            && (4..=7).contains(&field(self.read(CSR), MSISRANGE))
            && self.range() < 12
            && self.hclk_hz() > 0
            && (cr & HSERDY != 0) == (self.hse_hz.is_some() && cr & HSEON != 0)
            && self.sai_error().is_none()
            && SOURCES.iter().enumerate().all(|(i, &(o, f, _))| {
                let ready = self.read(o) & f != 0;
                self.due[i].is_none_or(|t| t > now && !ready && t.0 - now.0 <= SOURCES[i].2)
                    && self.requested(i) == (ready || self.due[i].is_some())
            })
    }
}
