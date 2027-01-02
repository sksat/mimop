//! RM0433 Rev 9 §8. Oscillators and PLLs stabilize on the enabling write. An
//! absent HSE leaves a pending SW request with SWS at the running source.
//! Trim and MCO selections are stored without analog drift or pad output.
pub mod registers;
use crate::{i2c::I2cId, spi::SpiId, usart::UsartId};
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
    #[serde(with = "mimop::state::array")]
    regs: [u32; 72],
    hse: Option<u32>,
    pub(crate) lse_hz: Option<u32>,
    bypass: bool,
    clocks: Clocks,
    frac: [u32; 3],
    cpu_rate: (u64, u64),
}

// RM0433 Rev 9 §8. At 2 MHz the range encoding still constrains VCO selection.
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
const HSERDY: u32 = 1 << 17;
const HSEBYP: u32 = 1 << 18;
const HSECSSON: u32 = 1 << 19;
/// HSECSSF in CIFR and HSECSSC in CICR.
const HSECSSF: u32 = 1 << 10;
const PLL1ON: u32 = 1 << 24;
const PLL_ON: u32 = 0x1500_0000;
const DIVR: [u32; 3] = [PLL1DIVR, PLL2DIVR, PLL3DIVR];

#[derive(Clone, Copy, Debug)]
pub enum Output {
    P,
    Q,
    R,
}

// Cross-products of CPU and kernel rates can exceed u64 before cancellation.
// PLLs share their input source, and each N has at most 22 significant bits.
fn reduced(n: u128, d: u128) -> (u64, u64) {
    let (mut a, mut b) = (n, d);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    ((n / a) as u64, (d / a) as u64)
}

const CPURSTF: u32 = 1 << 17;
const D1RSTF: u32 = 1 << 19;
const D2RSTF: u32 = 1 << 20;
const BORRSTF: u32 = 1 << 21;
const PINRSTF: u32 = 1 << 22;
const PORRSTF: u32 = 1 << 23;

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
    /// RM0433 Rev 9 §8.7.6 p.390, Table 84 p.496. Prefer the register reset
    /// over the conflicting trim note. Device calibration reads as zero.
    pub fn new(hse: Option<u32>, bypass: bool) -> Self {
        let mut r = Self {
            regs: [0; 72],
            hse,
            lse_hz: None,
            bypass,
            clocks: Clocks::default(),
            frac: [0; 3],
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
        // RM0433 Tables 67–76. All implemented sleep clocks default on.
        for offset in (AHB3LPENR..=APB4LPENR).step_by(4) {
            r.regs[offset as usize / 4] = mask(offset).unwrap();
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

    pub(crate) fn force_lsi(&mut self) {
        const LSION_LSIRDY: u32 = 3;
        self.regs[CSR as usize / 4] |= LSION_LSIRDY;
    }
    pub fn read(&self, offset: u32) -> Option<u32> {
        let offset = canonical(offset);
        mask(offset)?;
        Some(if offset == C2_AHB3ENR {
            0
        } else if offset == CSR && self.reg(BDCR) & 0x8300 == 0x8200 {
            // RM0433 RCC_CSR. RTC requests LSI independently of LSION.
            self.reg(CSR) | 2
        } else {
            self.reg(offset)
        })
    }

    pub(crate) fn write(
        &mut self,
        offset: u32,
        v: u32,
        lanes: u32,
        dbp: bool,
    ) -> Result<(), &'static str> {
        let offset = canonical(offset);
        if offset == C2_AHB3ENR {
            return Ok(());
        }
        if offset == CICR {
            self.regs[CIFR as usize / 4] &= !(v & lanes & HSECSSF);
            return Ok(());
        }
        let m = mask(offset).expect("decoded RCC register");
        let mut value = mimop_stm32_common::ip::merge(self.reg(offset), v, lanes, m);
        if offset == CIER && value != 0 {
            return Err("RCC_CIER clock interrupts");
        }
        if offset == BDCR {
            if !dbp {
                return Ok(());
            }
            value = self.backup_control(value)?;
        }
        if offset == GCR {
            value |= self.reg(GCR)
        }
        if offset == CR {
            // Only a reset ends HSECSSON.
            value |= self.reg(CR) & HSECSSON;
        }
        if offset == CSR {
            value = (value & 1) * 3;
        }
        if offset == RSR && v & lanes & 0x10000 != 0 {
            value = 0
        }
        let changed = self.reg(offset) ^ value;
        for (i, &div) in DIVR.iter().enumerate() {
            if offset == CR
                && changed & value & (PLL1ON << (2 * i)) != 0
                && self.reg(PLLCFGR) & (1 << (4 * i)) == 0
            {
                self.frac[i] = 0;
            }
            if self.reg(CR) & (PLL1ON << (2 * i)) != 0 {
                let locked = match offset {
                    // RM0433 Rev 9 §8.7: PLLSRC is shared, but each DIVMx has its own write protection.
                    PLLCKSELR => {
                        let protected = 3 | (63 << (4 + 8 * i));
                        value = (value & !protected) | (self.reg(offset) & protected);
                        continue;
                    }
                    PLLCFGR => (14 << (4 * i)) | (7 << (16 + 3 * i)),
                    _ if offset == div => u32::MAX,
                    _ => 0,
                };
                if changed & locked != 0 {
                    return Err([
                        "running PLL1 configuration locked",
                        "running PLL2 configuration locked",
                        "running PLL3 configuration locked",
                    ][i]);
                }
            }
        }
        // RM0433 Rev 9 §8.5.5 pp.347–348. A live modulator holds SH_REG while FRACEN is low.
        if offset == PLLCFGR {
            for (i, &div) in DIVR.iter().enumerate() {
                if changed & value & (1 << (4 * i)) != 0 {
                    self.frac[i] = self.reg(div + 4) >> 3;
                }
            }
        }
        if offset == AHB3RSTR && value >> 31 != 0 {
            return Err("RCC_AHB3RSTR.CPURST");
        }
        // A live PLL holds its input oscillator on. Requesting a PLL
        // with no input must not start the board oscillator implicitly.
        if offset == CR
            && self.reg(CR) & PLL_ON != 0
            && (value & PLL_ON != 0 || self.reg(CFGR) >> 3 & 7 == 3)
            && let Some(&bit) = OSC_ON.get((self.reg(PLLCKSELR) & 3) as usize)
        {
            value |= self.reg(CR) & bit;
            if bit == HSEON && self.reg(CR) & HSEON != 0 {
                value = (value & !HSEBYP) | (self.reg(CR) & HSEBYP);
            }
        }
        self.regs[offset as usize / 4] = value;
        self.update()
    }

    // RM0433 Rev 9 §8.7. RTCSEL locks on the first nonzero selection until VSWRST.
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

    // RM0433 Rev 9 §8.7. System resets accumulate flags and leave the backup domain powered.
    pub(crate) fn system_reset(&mut self, cause: mimop_stm32_common::ip::ResetCause) {
        let mut next = Self::new(self.hse, self.bypass);
        next.lse_hz = self.lse_hz;
        next.regs[BDCR as usize / 4] = self.reg(BDCR);
        next.regs[RSR as usize / 4] = self.reg(RSR) | cause.rsr();
        *self = next;
    }

    /// A failure of HSE that the clock security system sees (RM0433 §8.5.3).
    pub(crate) fn fail_hse(&mut self) -> Result<bool, &'static str> {
        const WATCHED: u32 = HSECSSON | HSERDY;
        if self.reg(CR) & WATCHED != WATCHED {
            return Ok(false);
        }
        let pll = self.reg(PLLCKSELR) & 3 == 2;
        let sysclk = self.reg(CFGR) >> 3 & 7;
        let cr = &mut self.regs[CR as usize / 4];
        *cr &= !(HSEON | HSERDY);
        if pll {
            *cr &= !(PLL_ON * 3);
        }
        if sysclk == 2 || sysclk == 3 && pll {
            *cr |= HSION;
            self.regs[CFGR as usize / 4] &= !0x3f;
        }
        self.regs[CIFR as usize / 4] |= HSECSSF;
        self.update().map(|()| true)
    }
    /// HSECSSF holds the NMI and the system break.
    pub(crate) fn clock_failed(&self) -> bool {
        self.reg(CIFR) & HSECSSF != 0
    }

    fn hsi(&self) -> u32 {
        HSI >> ((self.reg(CR) >> 3) & 3)
    }

    /// RM0433 Rev 9 §8.7.13 p.404 explicitly permits P=1. DS12110 Rev 11
    /// Tables 137–138 pp.234–235. Cross products avoid truncating ref.
    fn pll(&self, i: usize, src: [u32; 3]) -> Result<(u64, u64), &'static str> {
        let sel = self.reg(PLLCKSELR);
        let cfg = self.reg(PLLCFGR) >> (4 * i);
        let m = u64::from(sel >> (4 + 8 * i) & 63);
        if m == 0 {
            return Err(["DIVM1 is zero", "DIVM2 is zero", "DIVM3 is zero"][i]);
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
            return Err("RCC_PLLCFGR.RGE reference out of range");
        }
        let div = self.reg(DIVR[i]);
        let n = u64::from((div & 511) + 1);
        let p = u64::from((div >> 9 & 127) + 1);
        if i == 0 && p > 1 && !p.is_multiple_of(2) {
            return Err("RCC_PLL1DIVR.DIVP1 requires P=1 or even");
        }
        let frac = self.frac[i];
        let vco = input * (8192 * n + u64::from(frac));
        let m = m * 8192;
        let (lo, hi) = pll_vco_limits(cfg & 2 != 0, rge)
            .ok_or("RCC_PLLCFGR.VCOSEL requires RGE=0 for medium, 1..3 for wide")?;
        if !(lo * m * 1_000_000..=hi * m * 1_000_000).contains(&vco) {
            return Err("RCC_PLLCFGR.VCOSEL VCO out of range");
        }
        Ok((vco, m))
    }

    /// Exact enabled output in Hz, with PLL numbers 1 through 3.
    pub fn pll_output(&self, number: usize, output: Output) -> Option<(u64, u64)> {
        let i = number.checked_sub(1)?;
        let div = self.reg(*DIVR.get(i)?);
        let cr = self.reg(CR);
        if cr & (PLL1ON << (2 * i + 1)) == 0
            || self.reg(PLLCFGR) & (1 << (16 + 3 * i + output as usize)) == 0
        {
            return None;
        }
        let (n, d) = self.pll(i, [self.hsi(), CSI, self.hse.unwrap_or(0)]).ok()?;
        let factor = 1 + ((div >> [9, 16, 24][output as usize]) & 127);
        Some(reduced(n.into(), u128::from(d) * u128::from(factor)))
    }

    // RM0433 §8.5. SWS protects the old oscillator until the source switch.
    pub(crate) fn exit_stop(&mut self, run_d3: bool) -> Result<(), &'static str> {
        // RUN_D3 never entered system Stop; RM0433 §6.6's STOPF/STOPWUCK
        // transition applies only when system Stop is exited.
        if run_d3 {
            return Ok(());
        }
        let sw = (self.reg(CFGR) >> 6) & 1;
        let on = if sw == 0 { HSION } else { CSION };
        self.write(CR, on, on, false)?;
        self.write(CFGR, sw, 7, false)?;
        self.write(CR, 0, PLL_ON | HSEON | RC48ON, false)
    }
    fn update(&mut self) -> Result<(), &'static str> {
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

        let hsi = if cr & HSION != 0 { self.hsi() } else { 0 };
        let csi = if cr & CSION != 0 { CSI } else { 0 };
        let hse = if cr & HSEON != 0 && (cr & HSEBYP != 0) == self.bypass {
            self.hse.unwrap_or(0)
        } else {
            0
        };
        for i in 0..3 {
            let on = PLL1ON << (2 * i);
            if cr & on != 0 && self.pll(i, [hsi, csi, hse])?.0 != 0 {
                cr |= on << 1;
            }
        }
        cr |= 0xc020 | ((cr & RC48ON) << 1);
        for (hz, bit) in [(hsi, 2), (csi, 8), (hse, 17)] {
            if hz != 0 {
                cr |= 1 << bit
            }
        }
        self.regs[0] = cr;
        if sw == 3 && self.reg(PLLCFGR) & (1 << 16) == 0 {
            return Err("RCC_CFGR.SW disabled PLL1P");
        }
        let (vco, divisor) = self.pll_output(1, Output::P).unwrap_or((0, 1));
        // Rounding upward preserves fractional violations of voltage limits.
        let sources = [hsi, csi, hse, vco.div_ceil(divisor) as u32];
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

    /// DS12110 Rev 11 §7.3.1 Table 112 p.210. HCLK limits are half the CPU limits.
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

    fn usart_source(&self, id: UsartId) -> u32 {
        // RM0433 Table 59, stm32h743v RCC_D3CCIPR.LPUART1SEL.
        if id == UsartId::Lpuart1 {
            return self.reg(D3CCIPR) & 7;
        }
        (self.reg(D2CCIP2R) >> if id.apb2() { 3 } else { 0 }) & 7
    }

    fn independent_kernel(&self, id: UsartId, source: u32) -> Result<(u64, u64), &'static str> {
        let hz = match source {
            1 | 2 => {
                return self.pll_output(source as usize + 1, Output::Q).ok_or(
                    if id == UsartId::Lpuart1 {
                        "LPUART1SEL unavailable PLL Q"
                    } else if id.apb2() {
                        "USART16SEL unavailable PLL Q"
                    } else {
                        "USART234578SEL unavailable PLL Q"
                    },
                );
            }
            3 => {
                if self.reg(CR) & 3 != 0 {
                    self.hsi()
                } else {
                    0
                }
            }
            4 => {
                if self.reg(CR) & 0x280 != 0 {
                    CSI
                } else {
                    0
                }
            }
            5 => {
                if self.reg(BDCR) & 2 != 0 {
                    self.lse_hz.unwrap_or(0)
                } else {
                    0
                }
            }
            _ if id == UsartId::Lpuart1 => return Err("RCC_D3CCIPR.LPUART1SEL unsupported kernel"),
            _ if id.apb2() => return Err("RCC_D2CCIP2R.USART16SEL unsupported kernel"),
            _ => return Err("RCC_D2CCIP2R.USART234578SEL unsupported kernel"),
        };
        Ok((hz.into(), 1))
    }

    pub fn usart_hz(&self, id: UsartId) -> Result<u32, &'static str> {
        let source = self.usart_source(id);
        if source == 0 {
            return Ok(if id == UsartId::Lpuart1 {
                self.clocks.pclk4_hz
            } else if id.apb2() {
                self.clocks.pclk2_hz
            } else {
                self.clocks.pclk1_hz
            });
        }
        let (n, d) = self.independent_kernel(id, source)?;
        Ok(n.div_ceil(d) as u32)
    }

    /// Exact CPU cycles per kernel cycle. Ratios of rounded Hz would
    /// accumulate drift at large AHB and APB prescalers.
    pub fn usart_ratio(&self, id: UsartId) -> Result<Option<(u64, u64)>, &'static str> {
        if !self.usart_enabled(id) {
            return Ok(None);
        }
        let source = self.usart_source(id);
        if source == 0 {
            return Ok(Some(self.peripheral_ratio(id.gate().0)));
        }
        let rate = self.independent_kernel(id, source)?;
        Ok((rate.0 != 0).then(|| self.kernel_ratio(rate)))
    }

    pub(crate) fn usart_stop_kernel(&self, id: UsartId) -> Option<u32> {
        match self.usart_source(id) {
            3..=5 => self.usart_hz(id).ok().filter(|&hz| hz != 0),
            _ => None,
        }
    }

    /// Clocks that TIM2 and TIM15 to TIM17 can measure (RM0433 §8.7.6).
    pub(crate) fn measured_hz(&self, signal: u32) -> u32 {
        use crate::tim::signal;
        const HSIRDY: u32 = 1 << 2;
        const CSIRDY: u32 = 1 << 8;
        const RC48RDY: u32 = 1 << 13;
        const HSERDY: u32 = 1 << 17;
        let ready = |bit, hz| if self.reg(CR) & bit != 0 { hz } else { 0 };
        let lse = if self.reg(BDCR) & 2 != 0 {
            self.lse_hz.unwrap_or(0)
        } else {
            0
        };
        let lsi = if self.read(CSR).unwrap_or(0) & 2 != 0 {
            32_000
        } else {
            0
        };
        let hse = ready(HSERDY, self.hse.unwrap_or(0));
        let pll = |i, output| {
            self.pll_output(i, output)
                .map_or(0, |(n, d)| (n / d.max(1)) as u32)
        };
        let cfg = self.reg(CFGR);
        let output = |hz: u32, divider: u32| hz.checked_div(divider).unwrap_or(0);
        match signal {
            signal::LSE => lse,
            signal::LSI => lsi,
            signal::CSI => ready(CSIRDY, CSI),
            signal::HSE_DIV if cfg >> 8 & 63 > 1 => hse / (cfg >> 8 & 63),
            signal::MCO1 => output(
                match cfg >> 22 & 7 {
                    0 => ready(HSIRDY, self.hsi()),
                    1 => lse,
                    2 => hse,
                    3 => pll(1, Output::Q),
                    4 => ready(RC48RDY, 48_000_000),
                    _ => 0,
                },
                cfg >> 18 & 15,
            ),
            signal::MCO2 => output(
                match cfg >> 29 {
                    0 => self.clocks.sys_hz,
                    1 => pll(2, Output::P),
                    2 => hse,
                    3 => pll(1, Output::P),
                    4 => ready(CSIRDY, CSI),
                    5 => lsi,
                    _ => 0,
                },
                cfg >> 25 & 15,
            ),
            _ => 0,
        }
    }
    pub(crate) fn csi_ready(&self) -> bool {
        self.reg(CR) & (1 << 8) != 0
    }
    pub(crate) fn opamp_enabled(&self) -> bool {
        self.reg(APB1HENR) & 16 != 0 && !self.opamp_reset()
    }
    pub(crate) fn opamp_reset(&self) -> bool {
        self.reg(APB1HRSTR) & 16 != 0
    }
    pub(crate) fn dfsdm_enabled(&self) -> bool {
        self.reg(APB2ENR) & (1 << 28) != 0 && !self.dfsdm_reset()
    }
    pub(crate) fn dfsdm_reset(&self) -> bool {
        self.reg(APB2RSTR) & (1 << 28) != 0
    }
    pub(crate) fn comp_enabled(&self) -> bool {
        self.reg(APB4ENR) & (1 << 14) != 0 && !self.comp_reset()
    }
    pub(crate) fn comp_reset(&self) -> bool {
        self.reg(APB4RSTR) & (1 << 14) != 0
    }
    pub(crate) fn vref_enabled(&self) -> bool {
        self.reg(APB4ENR) & (1 << 15) != 0 && !self.vref_reset()
    }
    pub(crate) fn vref_reset(&self) -> bool {
        self.reg(APB4RSTR) & (1 << 15) != 0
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

    #[inline(always)]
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
        (self.reg(CFGR) >> 3 & 7) <= 3
            && self.cpu_rate.1 != 0
            && self.frac.iter().all(|&f| f < 8192)
    }

    pub(crate) fn timer_gate(&self, id: crate::tim::TimId) -> (bool, bool) {
        let (enable, reset) = if id.apb2() {
            (APB2ENR, APB2RSTR)
        } else {
            (APB1LENR, APB1LRSTR)
        };
        let bit = 1 << id.slot();
        let held = self.reg(reset) & bit != 0;
        (self.reg(enable) & bit != 0 && !held, held)
    }

    /// RM0433 Rev 9 §8.5.6 Table 57 pp.351–352. The common SYSCLK and D1CPRE factors cancel exactly.
    pub fn timer_divider(&self, apb2: bool) -> u64 {
        let ppre = apb(self.reg(D2CFGR) >> if apb2 { 8 } else { 4 });
        let multiplier = if self.reg(CFGR) & (1 << 15) != 0 {
            4
        } else {
            2
        };
        u64::from(ahb(self.reg(D1CFGR)) * (ppre / multiplier).max(1))
    }
}

impl Rcc {
    pub(crate) fn mdma_enabled(&self) -> bool {
        self.reg(AHB3ENR) & 1 != 0 && !self.mdma_reset()
    }
    pub(crate) fn mdma_reset(&self) -> bool {
        self.reg(AHB3RSTR) & 1 != 0
    }
    // RM0433 Rev 9 §§8.7.31, 8.7.43 pp.435, 458. AHB4ENR.BDMAEN gates BDMA and DMAMUX2 together.
    pub(crate) fn bdma_enabled(&self) -> bool {
        self.reg(AHB4ENR) & !self.reg(AHB4RSTR) & (1 << 21) != 0
    }
    pub(crate) fn bdma_reset(&self) -> bool {
        self.reg(AHB4RSTR) & (1 << 21) != 0
    }
    pub(crate) fn backup_enabled(&self) -> bool {
        self.reg(AHB4ENR) & (1 << 28) != 0
    }
    // RM0433 AHB1LPENR p.477. Kernel enables have no effect while the MAC is gated.
    pub(crate) fn eth_changes_in_sleep(&self) -> bool {
        let enabled = self.reg(AHB1ENR);
        enabled & (1 << 15) != 0
            && self.reg(AHB1RSTR) & (1 << 15) == 0
            && enabled & !self.reg(AHB1LPENR) & (7 << 15) != 0
    }
    pub(crate) fn eth_clocks(&self, sleep: bool) -> (u32, bool, u64) {
        let mask = if sleep { self.reg(AHB1LPENR) } else { u32::MAX };
        (
            (self.reg(AHB1ENR) & mask) >> 15 & 7,
            self.reg(AHB1RSTR) & (1 << 15) != 0,
            u64::from(ahb(self.reg(D1CFGR))),
        )
    }
    pub(crate) fn dma_clocks(&self) -> u32 {
        self.reg(AHB1ENR) & !self.reg(AHB1RSTR) & 3
    }
    pub(crate) fn mux_enabled(&self, offset: u32) -> bool {
        self.dma_clocks() != 0 && (offset >= 0x40 || !self.dma_reset(offset as usize / 32))
    }
    pub(crate) fn dma_reset(&self, i: usize) -> bool {
        self.reg(AHB1RSTR) & (1 << i) != 0
    }
    pub(crate) fn fmc_enabled(&self) -> bool {
        self.reg(AHB3ENR) & !self.reg(AHB3RSTR) & (1 << 12) != 0
    }
    pub(crate) fn fmc_reset(&self) -> bool {
        self.reg(AHB3RSTR) & (1 << 12) != 0
    }
    pub(crate) fn rng_enabled(&self) -> bool {
        self.reg(AHB2ENR) & !self.reg(AHB2RSTR) & 64 != 0
    }
    pub(crate) fn rng_reset(&self) -> bool {
        self.reg(AHB2RSTR) & 64 != 0
    }
}

impl Rcc {
    // AHB3, APB1L, APB2 and APB4 share the same ENR to RSTR displacement.
    pub(crate) fn link_reset(&self, (en, bit): (u32, u32)) -> bool {
        self.reg(en - (APB2ENR - APB2RSTR)) & (1 << bit) != 0
    }
    pub(crate) fn sleep_gate(&self, (en, bit): (u32, u32)) -> bool {
        self.reg(en + (AHB1LPENR - AHB1ENR)) & (1 << bit) != 0
    }
    #[inline(always)]
    pub(crate) fn link_enabled(&self, gate: (u32, u32)) -> bool {
        self.reg(gate.0) & (1 << gate.1) != 0 && !self.link_reset(gate)
    }
    fn peripheral_ratio(&self, en: u32) -> (u64, u64) {
        let (cfg, shift) = match en {
            APB2ENR => (D2CFGR, 8),
            APB4ENR => (D3CFGR, 4),
            _ => (D2CFGR, 4),
        };
        (
            u64::from(ahb(self.reg(D1CFGR)) * apb(self.reg(cfg) >> shift)),
            1,
        )
    }
    fn kernel_ratio(&self, (n, d): (u64, u64)) -> (u64, u64) {
        reduced(
            u128::from(self.cpu_rate.0) * u128::from(d),
            u128::from(self.cpu_rate.1) * u128::from(n),
        )
    }
    fn oscillator(&self, sel: u32) -> Option<(u64, u64)> {
        let cr = self.reg(CR);
        let hz = match sel {
            3 if cr & 3 != 0 => self.hsi(),
            4 if cr & 0x280 != 0 => CSI,
            5 if cr & (1 << 17) != 0 => self.hse?,
            _ => return None,
        };
        Some((hz.into(), 1))
    }
    pub(crate) fn lptim_ratio(
        &self,
        en: u32,
        sel: u32,
        stop: bool,
    ) -> Result<Option<(u64, u64)>, &'static str> {
        let hz = match sel {
            0 if !stop => return Ok(Some(self.peripheral_ratio(en))),
            1 if !stop => self.pll_output(2, Output::P),
            2 if !stop => self.pll_output(3, Output::R),
            3 if self.reg(BDCR) & 2 != 0 => Some((32768, 1)),
            4 if self.reg(CSR) & 2 != 0 => Some((32000, 1)),
            5 if !stop => self.per_ck()?,
            6..=7 => return Err("reserved LPTIM clock selection"),
            _ => None,
        };
        Ok(hz.map(|r| self.kernel_ratio(r)))
    }
    fn per_ck(&self) -> Result<Option<(u64, u64)>, &'static str> {
        match self.reg(D1CCIPR) >> 28 & 3 {
            sel @ 0..=2 => Ok(self.oscillator(3 + sel)),
            _ => Err("reserved RCC_D1CCIPR.CKPERSEL"),
        }
    }
    pub(crate) fn qspi_changes_in_sleep(&self) -> bool {
        self.link_enabled(crate::bus::quadspi::GATE) && self.reg(AHB3LPENR) & (1 << 14) == 0
    }
    pub(crate) fn qspi_ratio(&self, sleep: bool) -> Result<Option<(u64, u64)>, &'static str> {
        if !self.link_enabled(crate::bus::quadspi::GATE) || sleep && self.qspi_changes_in_sleep() {
            return Ok(None);
        }
        self.memory_ratio(4)
    }
    pub(crate) fn memory_ratio(&self, shift: u32) -> Result<Option<(u64, u64)>, &'static str> {
        let rate = match self.reg(D1CCIPR) >> shift & 3 {
            0 => return Ok(Some((ahb(self.reg(D1CFGR)).into(), 1))),
            1 => self.pll_output(1, Output::Q),
            2 => self.pll_output(2, Output::R),
            _ => self.per_ck()?,
        };
        Ok(rate.map(|r| self.kernel_ratio(r)))
    }
    /// The ratio to the CPU clock and the rate of `fdcan_ker_ck`.
    pub(crate) fn fdcan_clock(&self) -> Option<((u64, u64), u64)> {
        let (n, d) = match self.reg(D2CCIP1R) >> 28 & 3 {
            0 => self.oscillator(5),
            1 => self.pll_output(1, Output::Q),
            2 => self.pll_output(2, Output::Q),
            _ => None,
        }?;
        Some((self.kernel_ratio((n, d)), n / d))
    }

    // SPI123, SAI1, SAI23, SAI4A and SAI4B have independent switches.
    pub(crate) fn audio_selectors(&self) -> [u32; 5] {
        let d2 = self.reg(D2CCIP1R);
        let d3 = self.reg(D3CCIPR);
        [d2 >> 12, d2, d2 >> 6, d3 >> 21, d3 >> 24].map(|v| v & 7)
    }

    pub(crate) fn audio_source(&self, sel: u32) -> Result<(u64, u64), &'static str> {
        let hz = match sel {
            0 => self.pll_output(1, Output::Q),
            1 | 2 => self.pll_output(sel as usize + 1, Output::P),
            3 => return Ok(mimop_stm32_common::ip::sai::EXTERNAL_CLOCK),
            4 => self.per_ck()?,
            _ => return Err("unsupported SAI clock"),
        };
        Ok(hz.map(|hz| self.kernel_ratio(hz)).unwrap_or_default())
    }

    pub(crate) fn sai_ratio(&self, i: usize, j: usize) -> Result<(u64, u64), &'static str> {
        self.audio_source(self.audio_selectors()[Self::sai_mux(i, j)])
    }
    pub(crate) fn sai_mux(i: usize, j: usize) -> usize {
        match i {
            0 => 1,
            1 | 2 => 2,
            _ => 3 + j,
        }
    }
    pub(crate) fn spdif_ratio(&self) -> (u64, u64) {
        match self.reg(D2CCIP1R) >> 20 & 3 {
            0 => self.pll_output(1, Output::Q),
            sel @ 1..=2 => self.pll_output(sel as usize + 1, Output::R),
            _ => self.oscillator(3),
        }
        .map(|hz| self.kernel_ratio(hz))
        .unwrap_or_default()
    }
    pub(crate) fn spi_ckin(&self, id: SpiId) -> bool {
        id.index() < 3 && self.reg(D2CCIP1R) >> 12 & 7 == 3 && self.link_enabled(id.gate())
    }
    pub fn spi_ratio(&self, id: SpiId) -> Result<Option<(u64, u64)>, &'static str> {
        if !self.link_enabled(id.gate()) {
            return Ok(None);
        }
        let (reg, shift) = id.selector();
        let sel = self.reg(reg) >> shift & 7;
        let hz = if matches!(id, SpiId::Spi1 | SpiId::Spi2 | SpiId::Spi3) {
            match sel {
                0 => self.pll_output(1, Output::Q),
                1 | 2 => self.pll_output(sel as usize + 1, Output::P),
                3 => return Ok(None),
                4 => self.per_ck()?,
                _ => return Err("reserved RCC_D2CCIP1R.SPI123SEL"),
            }
        } else {
            match sel {
                0 => return Ok(Some(self.peripheral_ratio(id.gate().0))),
                1 | 2 => self.pll_output(sel as usize + 1, Output::Q),
                3..=5 => self.oscillator(sel),
                _ if id == SpiId::Spi6 => return Err("reserved RCC_D3CCIPR.SPI6SEL"),
                _ => return Err("reserved RCC_D2CCIP1R.SPI45SEL"),
            }
        };
        Ok(hz.map(|rate| self.kernel_ratio(rate)))
    }
    pub fn i2c_ratio(&self, id: I2cId) -> Option<(u64, u64)> {
        if !self.link_enabled(id.gate()) {
            return None;
        }
        let (reg, shift) = id.selector();
        let hz = match self.reg(reg) >> shift & 3 {
            0 => return Some(self.peripheral_ratio(id.gate().0)),
            1 => self.pll_output(3, Output::R),
            sel => self.oscillator(sel + 1),
        }?;
        Some(self.kernel_ratio(hz))
    }
    // I2cV2 accepts any proportional pair. Only oversized reduced fractions
    // need the rounded CPU and kernel rates (possible with fractional PLLs).
    pub(crate) fn i2c_ticks(&self, id: I2cId) -> Option<(u32, u32)> {
        let (n, d) = self.i2c_ratio(id)?;
        if let (Ok(n), Ok(d)) = (n.try_into(), d.try_into()) {
            return Some((n, d));
        }
        let kernel = (u128::from(self.cpu_rate.0) * u128::from(d))
            .div_ceil(u128::from(self.cpu_rate.1) * u128::from(n));
        Some((self.clocks.cpu_hz, kernel as u32))
    }
}
impl Rcc {
    pub(crate) fn security_reset(&self, bit: u32) -> bool {
        self.reg(AHB2RSTR) & bit != 0
    }
    pub(crate) fn security_div(&self, bit: u32, sleep: bool) -> u64 {
        if self.reg(AHB2ENR) & bit == 0
            || self.security_reset(bit)
            || sleep && self.reg(AHB2LPENR) & bit == 0
        {
            0
        } else {
            u64::from(ahb(self.reg(D1CFGR)))
        }
    }
}

impl Rcc {
    /// RM0433 §8.7.19. CPU cycles per asynchronous source cycle.
    pub fn adc_ratio(&self, block: crate::adc::Block) -> Result<Option<(u64, u64)>, &'static str> {
        if !self.link_enabled(block.gate()) {
            return Ok(None);
        }
        let rate = match self.reg(D3CCIPR) >> 16 & 3 {
            0 => self.pll_output(2, Output::P),
            1 => self.pll_output(3, Output::R),
            2 => self.per_ck()?,
            _ => return Err("reserved RCC_D3CCIPR.ADCSEL"),
        };
        Ok(rate.map(|r| self.kernel_ratio(r)))
    }
    /// RM0433 Figure 58 note 1 and §25.4.3. Any HPRE division selects sys_ck/2.
    pub fn adc_sclk(&self, block: crate::adc::Block) -> Option<(u64, u64)> {
        let cfg = self.reg(D1CFGR);
        self.link_enabled(block.gate()).then_some(reduced(
            if ahb(cfg) == 1 { 1 } else { 2 },
            ahb(cfg >> 8).into(),
        ))
    }
}
