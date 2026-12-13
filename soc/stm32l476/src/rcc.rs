//! Clock sources and bus dividers (RM0351 Rev 9 §6.2, §6.4).
//! Startup uses fixed HCLK deadlines for reproducible polling, independent of analog conditions.
//! HSE is unpopulated and never locks. MSIPLLEN without LSERDY halts. Losing
//! LSE cancels trimming. Calibration has no effect on the nominal rate.
//! HSIASFS and STOPWUCK are retained for Stop wakeup.
use crate::usart::UsartId;
use essiun_core::time::Tick;
use essiun_st_ip::merge;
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
fn writable(off: u32) -> u32 {
    match off {
        CR => 0x150d0bfd,
        ICSCR => 0x7f00ff00,
        CFGR => 0x7700bff3,
        PLLCFGR => 0xff73_7f73,
        PLLSAI1CFGR => 0xff737f00,
        PLLSAI2CFGR => 0xff037f00,
        CIER => 0x000006ff,
        CICR => 0x000007ff,
        AHB1RSTR => 0x00031103,
        AHB2RSTR => 0x000771ff,
        AHB3RSTR => 0x00000101,
        APB1RSTR1 => 0xf7fec23f,
        APB1RSTR2 => 0x00000027,
        APB2RSTR => 0x01677c01,
        AHB1ENR => 0x00031103,
        AHB2ENR => 0x000771ff,
        AHB3ENR => 0x00000101,
        APB1ENR1 => 0xf7fece3f,
        APB1ENR2 => 0x00000027,
        APB2ENR => 0x01677c81,
        AHB1SMENR => 0x00031303,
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
const PLLON: u32 = 1 << 24;
const PLLRDY: u32 = 1 << 25;
const SOURCES: [(u32, u32, u64); 5] = [
    (CR, 2, 4),
    (CR, 1 << 10, 8),
    (CSR, 2, 8),
    (BDCR, 2, 64),
    (CR, PLLRDY, 32),
];

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Rcc {
    #[serde(with = "essiun_core::state::array")]
    regs: [u32; 38],
    pub(crate) lse_present: bool,
    now: Tick,
    due: [Option<Tick>; 5],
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
            now: Tick(0),
            due: [None; 5],
            unsupported: None,
        }
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs.get(off as usize / 4).copied().unwrap_or(0)
    }
    pub fn unsupported(&self) -> Option<&'static str> {
        self.unsupported
    }
    pub(crate) fn take_error(&mut self) -> Option<&'static str> {
        self.unsupported.take()
    }
    fn range(&self) -> usize {
        let cr = self.read(CR);
        (if cr & 8 != 0 {
            cr >> 4
        } else {
            self.read(CSR) >> 8
        } & 15) as usize
    }
    pub fn msi_hz(&self) -> u32 {
        MSI.get(self.range()).copied().unwrap_or(0)
    }
    fn vco(&self) -> Option<u32> {
        let cfg = self.read(PLLCFGR);
        let input = match cfg & 3 {
            1 => self.msi_hz(),
            2 => 16_000_000,
            _ => return None,
        };
        let m = (cfg >> 4 & 7) + 1;
        let n = cfg >> 8 & 127;
        if !(8..=86).contains(&n) || !(2_660_000 * m..=16_000_000 * m).contains(&input) {
            return None;
        }
        let v = input as u64 * n as u64 / m as u64;
        (64_000_000..=344_000_000).contains(&v).then_some(v as u32)
    }
    pub fn pll_hz(&self) -> Option<u32> {
        self.output(24)
    }
    pub fn pll_q_hz(&self) -> Option<u32> {
        self.output(20)
    }
    pub fn pll_p_hz(&self) -> Option<u32> {
        self.output(16)
    }
    fn output(&self, bit: u32) -> Option<u32> {
        let cfg = self.read(PLLCFGR) >> bit;
        let div = if bit == 16 {
            match self.read(PLLCFGR) >> 27 {
                0 if cfg & 2 == 0 => 7,
                0 => 17,
                1 => return None,
                divider => divider,
            }
        } else {
            2 * ((cfg >> 1 & 3) + 1)
        };
        (cfg & 1 != 0).then_some(self.vco()? / div)
    }
    pub fn sysclk_hz(&self) -> u32 {
        match self.read(CFGR) >> 2 & 3 {
            0 => self.msi_hz(),
            1 => 16_000_000,
            3 => self.pll_hz().unwrap_or(0),
            _ => 0,
        }
    }
    pub fn hclk_hz(&self) -> u32 {
        self.sysclk_hz()
            >> [0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 6, 7, 8, 9]
                [(self.read(CFGR) >> 4 & 15) as usize]
    }
    fn pclk(&self, shift: u32) -> u32 {
        self.hclk_hz() >> (self.read(CFGR) >> shift & 7).saturating_sub(3)
    }
    pub fn pclk1_hz(&self) -> u32 {
        self.pclk(8)
    }
    pub fn pclk2_hz(&self) -> u32 {
        self.pclk(11)
    }
    pub fn kernel_hz(&self, id: UsartId) -> u32 {
        let sel = self.read(CCIPR) >> [0, 2, 4, 10][id.index()] & 3;
        match sel {
            0 if id == UsartId::Usart1 => self.pclk2_hz(),
            0 => self.pclk1_hz(),
            1 => self.sysclk_hz(),
            2 if self.read(CR) & 1024 != 0 => 16_000_000,
            3 if self.read(BDCR) & 2 != 0 => 32768,
            _ => 0,
        }
    }
    pub fn gate(&self, en: u32, bit: u8) -> bool {
        self.read(en) & !self.read(en - 0x20) & (1 << bit) != 0
    }
    pub fn write(&mut self, off: u32, value: u32, lanes: u32) {
        if off > CSR || !off.is_multiple_of(4) {
            return;
        }
        let old = self.read(off);
        let mut next = merge(old, value, lanes, writable(off));
        let cfg = self.read(PLLCFGR);
        let active = self.read(CFGR) >> 2 & 3;
        match off {
            CR => {
                if active == 0 || old & PLLON != 0 && cfg & 3 == 1 {
                    next |= 1;
                }
                if active == 1 || old & PLLON != 0 && cfg & 3 == 2 {
                    next |= 256;
                }
                if active == 3 {
                    next |= PLLON;
                }
                if next & 0x14000000 != 0 {
                    self.unsupported = Some("unsupported STM32L476 PLLSAI1/PLLSAI2");
                    return;
                }
                if next & 4 != 0 && self.read(BDCR) & 2 == 0 {
                    self.unsupported = Some("STM32L476 MSIPLLEN requires LSERDY");
                    return;
                }
            }
            PLLCFGR if self.read(CR) & PLLON != 0 => return,
            CSR if value & lanes & (1 << 23) != 0 => next &= 0x007fffff,
            CICR => {
                self.regs[CIFR as usize / 4] &= !(value & lanes);
                return;
            }
            _ => {}
        }
        self.regs[off as usize / 4] = next;
        if self.range() >= MSI.len() {
            self.unsupported = Some("STM32L476 reserved MSI range");
        } else if self.read(CR) & PLLON != 0 && self.vco().is_none() && cfg & 3 != 3 {
            self.unsupported = Some("STM32L476 invalid PLL source, divider or VCO frequency");
        }
        if self.unsupported.is_some() {
            self.regs[off as usize / 4] = old;
            return;
        }
        self.update();
    }
    fn source_ready(&self, source: u32) -> bool {
        match source {
            0 => self.read(CR) & 2 != 0,
            1 => self.read(CR) & 1024 != 0,
            3 => self.read(CR) & PLLRDY != 0 && self.pll_hz().is_some(),
            _ => false,
        }
    }
    fn requested(&self, index: usize) -> bool {
        let cr = self.read(CR);
        match index {
            0 => cr & 1 != 0,
            1 => cr & 0x300 != 0,
            2 => self.read(CSR) & 1 != 0,
            3 => self.lse_present && self.read(BDCR) & 1 != 0,
            _ => {
                cr & PLLON != 0
                    && match self.read(PLLCFGR) & 3 {
                        1 => cr & 2 != 0,
                        2 => cr & 1024 != 0,
                        _ => false,
                    }
            }
        }
    }
    fn update(&mut self) {
        for (i, (off, flag, delay)) in SOURCES.into_iter().enumerate() {
            if !self.requested(i) {
                self.regs[off as usize / 4] &= !flag;
                self.due[i] = None;
            } else if self.read(off) & flag == 0 && self.due[i].is_none() {
                self.due[i] = self.now.0.checked_add(delay).map(Tick);
            }
        }
        if self.read(BDCR) & 2 == 0 {
            self.regs[0] &= !4;
        }
        let sw = self.read(CFGR) & 3;
        if self.source_ready(sw) {
            self.regs[2] = self.regs[2] & !12 | sw << 2;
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
                    self.regs[off as usize / 4] |= flag;
                    self.regs[CIFR as usize / 4] |= 1 << [2, 3, 0, 1, 5][i];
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
                    CR => 2 | 1024 | PLLRDY,
                    CFGR => 12,
                    BDCR => 2,
                    CSR => 0xff00_0002,
                    CIFR => 0x2f,
                    CICR => return word == 0,
                    _ => 0,
                };
                (word ^ reset.regs[i]) & !(writable(off) | hardware) == 0
            })
            && self.source_ready(self.read(CFGR) >> 2 & 3)
            && (cr & 4 == 0 || self.read(BDCR) & 2 != 0)
            && (cr & PLLON == 0 || self.read(PLLCFGR) & 3 == 3 || self.vco().is_some())
            && self.range() < 12
            && self.hclk_hz() > 0
            && self.read(CR) & 0x14020000 == 0
            && SOURCES.iter().enumerate().all(|(i, &(o, f, _))| {
                let ready = self.read(o) & f != 0;
                self.due[i].is_none_or(|t| t > now && !ready && t.0 - now.0 <= SOURCES[i].2)
                    && self.requested(i) == (ready || self.due[i].is_some())
            })
    }
}
