//! RM0433 §8. Oscillators and PLL1 stabilize on the enabling write. An
//! absent HSE leaves a pending SW request with SWS at the running source.
//! Trim and MCO selections are stored without analog drift or pad output.
pub mod registers;
use crate::usart::UsartId;
use registers::*;

#[derive(serde::Serialize, serde::Deserialize, Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct Clocks {
    pub sys_hz: u32,
    pub cpu_hz: u32,
    pub hclk_hz: u32,
    pub pclk1_hz: u32,
    pub pclk2_hz: u32,
    pub pclk3_hz: u32,
    pub pclk4_hz: u32,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct Rcc {
    #[serde(with = "essiun_core::state::array")]
    regs: [u32; 72],
    hse: Option<u32>,
    pub(crate) lse_hz: Option<u32>,
    bypass: bool,
    clocks: Clocks,
    cpu_rate: (u64, u64),
}

// RM0433 §8. At 2 MHz the range encoding still constrains VCO selection.
fn pll_vco_limits(medium: bool, rge: u32) -> Option<(u64, u64)> {
    match (medium, rge) {
        (true, 0) => Some((150, 420)),
        (false, 1..=3) => Some((192, 960)),
        _ => None,
    }
}

const HSION: u32 = 1;
const CSION: u32 = 1 << 7;
const RC48ON: u32 = 1 << 12;
const HSEON: u32 = 1 << 16;
const HSEBYP: u32 = 1 << 18;
const PLL1ON: u32 = 1 << 24;
const CPURSTF: u32 = 1 << 17;
const D1RSTF: u32 = 1 << 19;
const D2RSTF: u32 = 1 << 20;
const BORRSTF: u32 = 1 << 21;
const PINRSTF: u32 = 1 << 22;
const PORRSTF: u32 = 1 << 23;
const SFTRSTF: u32 = 1 << 24;
const OSC_ON: [u32; 3] = [HSION, CSION, HSEON];
const HSI: u32 = 64_000_000;
const CSI: u32 = 4_000_000;

fn ahb(field: u32) -> u32 {
    [1, 1, 1, 1, 1, 1, 1, 1, 2, 4, 8, 16, 64, 128, 256, 512][(field & 15) as usize]
}

fn apb(field: u32) -> u32 {
    [1, 1, 1, 1, 2, 4, 8, 16][(field & 7) as usize]
}

impl Rcc {
    /// 要確認 Rev V CSICFGR reset and trim width. Calibration option bytes
    /// are deterministic zero. Other register defaults use STM32H743.svd.
    pub fn new(hse: Option<u32>, bypass: bool) -> Self {
        let mut r = Self {
            regs: [0; 72],
            hse,
            lse_hz: None,
            bypass,
            clocks: Clocks::default(),
            cpu_rate: (0, 1),
        };
        for (offset, v) in [
            (CR, 0x83),
            (RSR, PORRSTF | BORRSTF | PINRSTF | D1RSTF | D2RSTF | CPURSTF),
            (HSICFGR, 0x4000_0000),
            (CSICFGR, 0x2000_0000),
            (PLLCKSELR, 0x0202_0200),
            (PLLCFGR, 0x01ff_0000),
            (PLL1DIVR, 0x0101_0280),
            (PLL2DIVR, 0x0101_0280),
            (PLL3DIVR, 0x0101_0280),
        ] {
            r.regs[offset as usize / 4] = v
        }
        r.update().expect("valid HSI reset");
        r
    }

    pub fn clocks(&self) -> Clocks {
        self.clocks
    }

    fn reg(&self, offset: u32) -> u32 {
        self.regs[offset as usize / 4]
    }

    pub fn read(&self, offset: u32) -> Option<u32> {
        let offset = canonical(offset);
        mask(offset)?;
        Some(self.reg(offset))
    }

    pub(crate) fn write(
        &mut self,
        offset: u32,
        v: u32,
        lanes: u32,
        dbp: bool,
    ) -> Result<(), &'static str> {
        let offset = canonical(offset);
        let m = mask(offset).expect("decoded RCC register");
        let mut value = essiun_st_ip::merge(self.reg(offset), v, lanes, m);
        if offset == BDCR {
            if !dbp {
                return Ok(());
            }
            value = self.backup_control(value)?;
        }
        if offset == CSR {
            value = (value & 1) * 3;
        }
        if offset == RSR && v & lanes & 0x10000 != 0 {
            value = 0
        }
        if offset == CR {
            if value & (1 << 26) != 0 {
                return Err("RCC_CR.PLL2ON");
            }
            if value & (1 << 28) != 0 {
                return Err("RCC_CR.PLL3ON");
            }
        }
        if offset == AHB3RSTR && value >> 31 != 0 {
            return Err("RCC_AHB3RSTR.CPURST");
        }
        // A live PLL holds its input oscillator on. Requesting a PLL
        // with no input must not start the board oscillator implicitly.
        if offset == CR
            && self.reg(CR) & value & PLL1ON != 0
            && let Some(&bit) = OSC_ON.get((self.reg(PLLCKSELR) & 3) as usize)
        {
            value |= self.reg(CR) & bit;
        }
        self.regs[offset as usize / 4] = value;
        self.update()
    }

    // RM0433 §8.7. RTCSEL locks on the first nonzero selection until VSWRST.
    fn backup_control(&self, mut value: u32) -> Result<u32, &'static str> {
        const LSEON: u32 = 1;
        const LSERDY: u32 = 1 << 1;
        const LSEBYP: u32 = 1 << 2;
        const RTCSEL: u32 = 3 << 8;
        const RESET: u32 = 1 << 16;
        if value & RESET != 0 {
            return Ok(RESET);
        }
        if value & (1 << 5) != 0 {
            return Err("RCC_BDCR.LSECSSON");
        }
        let old = self.reg(BDCR);
        if old & RTCSEL != 0 {
            value = (value & !RTCSEL) | (old & RTCSEL);
        }
        if old & LSEON != 0 {
            value = (value & !LSEBYP) | (old & LSEBYP);
        }
        value &= !LSERDY;
        if value & (LSEON | LSEBYP) == LSEON && self.lse_hz.is_some() {
            value |= LSERDY;
        }
        Ok(value)
    }

    // RM0433 §8.7. System resets accumulate flags and leave the backup domain powered.
    pub(crate) fn system_reset(&mut self, software: bool) {
        let mut next = Self::new(self.hse, self.bypass);
        next.lse_hz = self.lse_hz;
        next.regs[BDCR as usize / 4] = self.reg(BDCR);
        next.regs[RSR as usize / 4] =
            self.reg(RSR) | PINRSTF | CPURSTF | if software { SFTRSTF } else { 0 };
        *self = next;
    }

    fn hsi(&self) -> u32 {
        HSI >> ((self.reg(CR) >> 3) & 3)
    }

    /// 要確認 RM0433 Rev 8 PLL1P divide-by-one exception and rev V wide
    /// VCO limits. DIVP1 encodes P-1. Cross products avoid truncating ref.
    fn pll(&self, src: [u32; 3]) -> Result<(u64, u64), &'static str> {
        let sel = self.reg(PLLCKSELR);
        let cfg = self.reg(PLLCFGR);
        let m = u64::from(sel >> 4 & 63);
        if m == 0 {
            return Err("RCC_PLLCKSELR.DIVM1 is zero");
        }
        let input = u64::from(
            *src.get((sel & 3) as usize)
                .ok_or("RCC_PLLCKSELR.PLLSRC disabled")?,
        );
        if input == 0 {
            return Ok((0, 1));
        }
        let rge = (cfg >> 2) & 3;
        let low = (m * 1_000_000) << rge;
        if !(low..=low * 2).contains(&input) {
            return Err("RCC_PLLCFGR.PLL1RGE reference out of range");
        }
        let div = self.reg(PLL1DIVR);
        let n = u64::from((div & 511) + 1);
        let p = u64::from((div >> 9 & 127) + 1);
        if p > 1 && !p.is_multiple_of(2) {
            return Err("RCC_PLL1DIVR.DIVP1 requires P=1 or even");
        }
        let vco = input * n;
        let (lo, hi) = pll_vco_limits(cfg & 2 != 0, rge)
            .ok_or("RCC_PLLCFGR.PLL1VCOSEL requires PLL1RGE=0 for medium, 1..3 for wide")?;
        if !(lo * m * 1_000_000..=hi * m * 1_000_000).contains(&vco) {
            return Err("RCC_PLLCFGR.PLL1VCOSEL VCO out of range");
        }
        Ok((vco, m * p))
    }

    fn update(&mut self) -> Result<(), &'static str> {
        if self.reg(PLLCFGR) & 1 != 0 && self.reg(PLL1FRACR) != 0 {
            return Err("RCC_PLL1FRACR.FRACN1 fractional PLL1");
        }
        let mut cr = self.reg(CR) & mask(CR).unwrap();
        let cf = self.reg(CFGR);
        let old = cf >> 3 & 7;
        let sw = cf & 7;
        if sw > 3 {
            return Err("RCC_CFGR.SW reserved source");
        }
        // Hardware protects the source selected by SWS until the switch.
        cr |= if old == 3 {
            PLL1ON
        } else {
            OSC_ON[old as usize]
        };
        let pll_on = cr & PLL1ON != 0;
        let hsi = if cr & HSION != 0 { self.hsi() } else { 0 };
        let csi = if cr & CSION != 0 { CSI } else { 0 };
        let hse = if cr & HSEON != 0 && (cr & HSEBYP != 0) == self.bypass {
            self.hse.unwrap_or(0)
        } else {
            0
        };
        let (vco, divisor) = if pll_on {
            self.pll([hsi, csi, hse])?
        } else {
            (0, 1)
        };
        // Round displayed Hz up so even a fractional excess trips the limits.
        let pll = vco.div_ceil(divisor) as u32;
        cr |= 0xc020 | ((cr & RC48ON) << 1);
        for (hz, bit) in [(hsi, 2), (csi, 8), (hse, 17), (pll, 25)] {
            if hz != 0 {
                cr |= 1 << bit
            }
        }
        self.regs[0] = cr;
        let sources = [
            hsi,
            csi,
            hse,
            if self.reg(PLLCFGR) & (1 << 16) != 0 {
                pll
            } else {
                0
            },
        ];
        let active = if sources[sw as usize] != 0 { sw } else { old };
        self.regs[CFGR as usize / 4] = (cf & !0x38) | (active << 3);
        let sys_hz = sources[active as usize];
        if sys_hz == 0 {
            return Err("RCC_CFGR.SWS lost active clock");
        }
        let d1 = self.reg(D1CFGR);
        let d2 = self.reg(D2CFGR);
        let prescaler = ahb(d1 >> 8);
        self.cpu_rate = if active == 3 {
            (vco, divisor * u64::from(prescaler))
        } else {
            (u64::from(sys_hz), u64::from(prescaler))
        };
        let cpu_hz = sys_hz.div_ceil(prescaler);
        let hclk_hz = cpu_hz.div_ceil(ahb(d1));
        self.clocks = Clocks {
            sys_hz,
            cpu_hz,
            hclk_hz,
            pclk1_hz: hclk_hz.div_ceil(apb(d2 >> 4)),
            pclk2_hz: hclk_hz.div_ceil(apb(d2 >> 8)),
            pclk3_hz: hclk_hz.div_ceil(apb(d1 >> 4)),
            pclk4_hz: hclk_hz.div_ceil(apb(self.reg(D3CFGR) >> 4)),
        };
        Ok(())
    }

    /// 要確認 DS12110 rev V voltage limits, in CPU MHz. HCLK is limited to half.
    pub(crate) fn check(&self, vos: usize) -> Result<(), &'static str> {
        let max = [480, 400, 300, 200][vos] * 1_000_000;
        if self.clocks.cpu_hz > max {
            return Err("RCC CPU clock exceeds VOS limit");
        }
        if self.clocks.hclk_hz > max / 2 {
            return Err("RCC HCLK exceeds VOS limit");
        }
        Ok(())
    }

    pub fn usart_hz(&self, id: UsartId) -> Result<u32, &'static str> {
        let second = id.apb2();
        match self.reg(D2CCIP2R) >> (if second { 3 } else { 0 }) & 7 {
            0 => Ok(if second {
                self.clocks.pclk2_hz
            } else {
                self.clocks.pclk1_hz
            }),
            3 => Ok(if self.reg(CR) & 3 != 0 { self.hsi() } else { 0 }),
            4 => Ok(if self.reg(CR) & 0x280 != 0 { CSI } else { 0 }),
            _ if second => Err("RCC_D2CCIP2R.USART16SEL unsupported kernel"),
            _ => Err("RCC_D2CCIP2R.USART234578SEL unsupported kernel"),
        }
    }

    /// Exact CPU cycles per kernel cycle. Ratios of rounded Hz would
    /// accumulate drift at large AHB and APB prescalers.
    pub fn usart_ratio(&self, id: UsartId) -> Result<Option<(u64, u64)>, &'static str> {
        if !self.usart_enabled(id) {
            return Ok(None);
        }
        let hz = self.usart_hz(id)?;
        if hz == 0 {
            return Ok(None);
        }
        let mux = if id.apb2() { 3 } else { 0 };
        if (self.reg(D2CCIP2R) >> mux) & 7 == 0 {
            let ppre = if id.apb2() { 8 } else { 4 };
            let divider = ahb(self.reg(D1CFGR)) * apb(self.reg(D2CFGR) >> ppre);
            Ok(Some((u64::from(divider), 1)))
        } else {
            let (num, den) = self.cpu_rate;
            Ok(Some((num, den * u64::from(hz))))
        }
    }

    pub(crate) fn csi_ready(&self) -> bool {
        self.reg(CR) & (1 << 8) != 0
    }
    pub(crate) fn syscfg_enabled(&self) -> bool {
        self.reg(APB4ENR) & 2 != 0 && !self.syscfg_reset()
    }
    pub(crate) fn syscfg_reset(&self) -> bool {
        self.reg(APB4RSTR) & 2 != 0
    }
    pub(crate) fn gpio_enabled(&self, i: usize) -> bool {
        self.reg(AHB4ENR) & !self.reg(AHB4RSTR) & (1 << i) != 0
    }

    pub(crate) fn gpio_reset(&self, i: usize) -> bool {
        self.reg(AHB4RSTR) & (1 << i) != 0
    }

    pub(crate) fn usart_enabled(&self, id: UsartId) -> bool {
        let (en, rst, bit) = id.gate();
        self.reg(en) & !self.reg(rst) & bit != 0
    }

    pub(crate) fn usart_reset(&self, id: UsartId) -> bool {
        let (_, rst, bit) = id.gate();
        self.reg(rst) & bit != 0
    }

    pub(crate) fn input(&self) -> (Option<u32>, bool) {
        (self.hse, self.bypass)
    }
    pub(crate) fn valid_saved_state(&self) -> bool {
        (self.reg(CFGR) >> 3 & 7) <= 3 && self.cpu_rate.1 != 0
    }
}
