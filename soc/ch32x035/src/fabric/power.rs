//! HSI/1024 keeps running while the HCLK cycle counter is stopped.
use super::*;
pub(super) const PWREN: u32 = 1 << 28;
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Power {
    pub(super) ctl: u32,
    window: u32,
    prescaler: u32,
    wake: Option<u64>,
}
impl Default for Power {
    fn default() -> Self {
        Self {
            ctl: 1024,
            window: 63,
            prescaler: 0,
            wake: None,
        }
    }
}
impl Power {
    fn period(&self) -> u64 {
        let scale = match self.prescaler {
            0 | 1 => 1,
            14 => 10240,
            15 => 61440,
            n => 1 << (n - 1),
        };
        1024 * scale * (1 + u64::from(self.window))
    }
    pub(super) fn valid(&self) -> bool {
        self.window < 64 && self.prescaler < 16 && self.ctl & !0xc02 == 0
    }
}
impl Fabric {
    pub(super) fn power_access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or_default();
        let p = &mut self.power;
        let reg = match a {
            0x40007000 if self.apb1 & !self.rst1 & PWREN != 0 && v & !0xc02 == 0 => &mut p.ctl,
            0x40007004 if w.is_none() => return Ok(0),
            0x40026400 if v & !2 == 0 => {
                if w.is_some() {
                    if v == 0 {
                        p.wake = None
                    } else if p.wake.is_none() {
                        if p.window == 0 {
                            return Err("unsupported AWU window zero".into());
                        }
                        p.wake = Some(self.now + p.period());
                    }
                }
                return Ok(u32::from(p.wake.is_some()) * 2);
            }
            0x40026404 if v < 64 && (p.wake.is_none() || w.is_none()) => &mut p.window,
            0x40026408 if v < 16 && (p.wake.is_none() || w.is_none()) => &mut p.prescaler,
            _ => return Err(format!("unsupported PWR/AWU {a:#x} {w:x?}")),
        };
        if w.is_some() {
            *reg = v
        }
        Ok(*reg)
    }
    pub(super) fn awu_due(&self) -> u64 {
        self.power.wake.map_or(u64::MAX, |t| {
            self.last
                .saturating_add(t.saturating_sub(self.sync_tick).div_ceil(self.div()))
        })
    }
    pub(crate) fn awu_event(&mut self) {
        if let Some(t) = self.power.wake
            && t <= self.now
        {
            self.power.wake = Some(t + self.power.period());
            self.exti.awu();
        }
    }
    pub(crate) fn deep_until(&self) -> u64 {
        if self.flash_due() != u64::MAX {
            return 0;
        }
        self.power
            .wake
            .unwrap_or(u64::MAX)
            .min(self.watch.expiry.unwrap_or(u64::MAX))
    }
    pub(crate) fn reset_on_sleep(&mut self) -> bool {
        let reset = self.program.obr & (8 << ((self.power.ctl >> 1) & 1)) == 0;
        if reset {
            self.watch.cause |= 1 << 31
        }
        reset
    }
}
