use super::*;
pub(super) const DMA1EN: u32 = 1;
pub(super) const AHB_RESET: u32 = 0x21004;
const GPIO_GATES: u32 = 0b11100;
const USART4EN: u32 = 1 << 19;
pub(super) const AFIOEN: u32 = 1;
const IOPCEN: u32 = 16;
const CTLR: u32 = 0;
const CFGR0: u32 = 4;
const APB2PRSTR: u32 = 12;
const APB1PRSTR: u32 = 16;
const AHBPCENR: u32 = 20;
const APB2PCENR: u32 = 24;
const APB1PCENR: u32 = 28;
const CTLR_RESET: u32 = 0x83;
const HPRE: u32 = 0xf0;
const HPRE_SHIFT: u32 = 4;
pub(super) const CFGR_RESET: u32 = 0x50;
pub(super) const IOPAEN: u32 = 4;
pub(super) const AFIO_RESET: u32 = 0x45;
pub(super) const EXTICR1: u32 = 0x40010008;
pub(super) const EXTICR2: u32 = 0x4001000c;
pub(super) const PCFR1: u32 = 0x40010004;
pub(super) const AFIO_CTLR: u32 = 0x40010018;
const AF_REMAP: u32 = 0xffffff;
pub(super) const USART1EN: u32 = 1 << 14;
const SERIAL_APB1: u32 = 7 << 17;
const PC17_TX: u32 = 5 << 12;
impl Fabric {
    pub fn div(&self) -> u64 {
        let h = self.cfgr >> HPRE_SHIFT;
        if h < 8 { h as u64 + 1 } else { 2 << (h - 8) }
    }

    pub fn uart4_route(&self) -> (bool, bool) {
        let enabled = self.apb1 & !self.rst1 & USART4EN != 0
            && self.apb2 & !self.rst2 & (IOPCEN | AFIOEN) == IOPCEN | AFIOEN
            && self.pcfr & PC17_TX == PC17_TX;
        let c = &self.gpio[2];
        (enabled && c.af_output(17), enabled && c.input(16))
    }

    pub(super) fn rcc(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        let reg = match a {
            40 if v & !(usbfs::GATE | pd::GATE | 8192) == 0 => {
                if w.is_some() {
                    self.usb_reset = v & usbfs::GATE != 0;
                    self.pioc.reset = v & 8192 != 0;
                    if self.pioc.reset {
                        self.pioc = Default::default();
                        self.pioc.reset = true;
                        self.resolve()?;
                    }
                    self.pd.reset = v & pd::GATE != 0;
                    if self.pd.reset {
                        self.pd.clear();
                    }
                }
                return Ok((u32::from(self.usb_reset) * usbfs::GATE)
                    | (u32::from(self.pioc.reset) << 13)
                    | (u32::from(self.pd.reset) * pd::GATE));
            }
            36 => return self.watch.flags(w),
            CTLR if w.is_none() || v == CTLR_RESET => return Ok(CTLR_RESET),
            CFGR0 if v & !HPRE == 0 => &mut self.cfgr,
            APB2PRSTR if v & !(GPIO_GATES | AFIOEN | USART1EN | ADC | SPI | TIM1EN) == 0 => {
                if v & ADC != 0 {
                    self.adc = Default::default();
                }
                if v & SPI != 0 {
                    self.buses.reset_spi();
                }
                if v & TIM1EN != 0 {
                    self.tim[0] = Timer::default()
                }
                if v & USART1EN != 0 {
                    self.serial[0] = Default::default()
                }
                if v & AFIOEN != 0 {
                    self.pcfr = 0;
                    self.exti.sources = [0; 2];
                    self.afio_ctl = AFIO_RESET
                }
                for (i, port) in self.gpio.iter_mut().enumerate() {
                    if v & (IOPAEN << i) != 0 {
                        *port = Port::default()
                    }
                }
                &mut self.rst2
            }
            APB1PRSTR if v & !(TIM2EN | WWDG | I2C | TIM3EN | SERIAL_APB1 | power::PWREN) == 0 => {
                if v & power::PWREN != 0 {
                    self.power.ctl = 1024;
                    self.update_pvd();
                }
                for (i, uart) in self.serial.iter_mut().enumerate().skip(1) {
                    if v & (1 << (16 + i)) != 0 {
                        *uart = Default::default()
                    }
                }
                if v & WWDG != 0 {
                    self.watch.reset_window();
                }
                if v & I2C != 0 {
                    self.buses.reset_i2c();
                }
                if v & TIM2EN != 0 {
                    self.tim[1] = Timer::default()
                }
                if v & TIM3EN != 0 {
                    self.tim[2] = Timer::general()
                }
                &mut self.rst1
            }
            AHBPCENR if v & !(AHB_RESET | DMA1EN) == 0 => {
                if w.is_some() && v & pd::GATE == 0 && self.pd.due() != u64::MAX {
                    return Err("USB PD clock gated during frame".into());
                }
                &mut self.ahb
            }
            APB2PCENR if v & !(GPIO_GATES | AFIOEN | USART1EN | ADC | SPI | TIM1EN) == 0 => {
                if w.is_some() {
                    gate_deadline(&mut self.adc.pending, self.cycles, self.apb2, v, ADC);
                    gate_deadline(&mut self.buses.pending, self.cycles, self.apb2, v, SPI);
                }
                &mut self.apb2
            }
            APB1PCENR if v & !(TIM2EN | WWDG | I2C | TIM3EN | SERIAL_APB1 | power::PWREN) == 0 => {
                if w.is_some() {
                    gate_deadline(&mut self.buses.event, self.cycles, self.apb1, v, I2C);
                    self.watch.gate(self.cycles, v & WWDG != 0)
                }
                &mut self.apb1
            }
            _ => return Err(format!("unsupported RCC +{a:#x} bits {v:#x}")),
        };
        if w.is_some() {
            *reg = v
        }
        Ok(*reg)
    }

    pub(super) fn afio(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        let reg = match a {
            EXTICR1 | EXTICR2
                if n == 4
                    && self.apb2 & !self.rst2 & AFIOEN != 0
                    && (a == EXTICR1 || v <= 0xffff)
                    && v & (v >> 1) & 0x55555555 == 0 =>
            {
                &mut self.exti.sources[((a - EXTICR1) / 4) as usize]
            }
            PCFR1 if self.apb2 & !self.rst2 & AFIOEN != 0 && v & !AF_REMAP == 0 => &mut self.pcfr,
            AFIO_CTLR if self.apb2 & !self.rst2 & AFIOEN != 0 && n == 4 && v & !0xcf == 0 => {
                &mut self.afio_ctl
            }
            _ => return Err(format!("unsupported MMIO {a:#x}/{n} {w:x?}")),
        };
        if let Some(val) = w {
            *reg = val
        }
        Ok(*reg)
    }
}

impl Fabric {
    pub(super) fn valid_clocks(&self) -> bool {
        self.cfgr & !HPRE == 0
            && self.pcfr & !AF_REMAP == 0
            && self.afio_ctl & !0xcf == 0
            && self.ahb & !(AHB_RESET | DMA1EN) == 0
            && (self.rst1 | self.apb1)
                & !(TIM2EN | WWDG | I2C | TIM3EN | SERIAL_APB1 | power::PWREN)
                == 0
            && (self.rst2 | self.apb2) & !(GPIO_GATES | AFIOEN | USART1EN | ADC | SPI | TIM1EN) == 0
    }
}
