//! HSI/1024 keeps running while the HCLK cycle counter is stopped.
use super::*;
pub(super) const PWREN: u32 = 1 << 28;
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Power {
    pub(super) ctl: u32,
    pub(super) mv: u32,
    below: bool,
    window: u32,
    prescaler: u32,
    wake: Option<u64>,
}
impl Default for Power {
    fn default() -> Self {
        Self {
            ctl: 1024,
            mv: 3300,
            below: false,
            window: 63,
            prescaler: 0,
            wake: None,
        }
    }
}
impl Power {
    fn flash_asleep(&self) -> bool {
        self.ctl & 0x600 == 0x600
    }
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
        self.window < 64 && self.prescaler < 16 && self.ctl & !0xe62 == 0
    }
}
impl Fabric {
    pub(super) fn update_pvd(&mut self) {
        let p = &mut self.power;
        let low = [2100, 2300, 3000, 4000][(p.ctl >> 5 & 3) as usize];
        let below = if p.below {
            p.mv < low + 20
        } else {
            p.mv <= low
        };
        if below != p.below {
            p.below = below;
            self.exti.pvd(below);
        }
    }
    pub(super) fn power_access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or_default();
        let p = &mut self.power;
        let asleep = p.flash_asleep();
        let reg = match a {
            0x40007000
                if self.apb1 & !self.rst1 & PWREN != 0 && v & !0xe62 == 0 && v & 0xc00 != 0x800 =>
            {
                &mut p.ctl
            }
            0x40007004 if w.is_none() => {
                return Ok((u32::from(p.below) << 2) | (u32::from(asleep) << 9));
            }
            0x40026400 if v & !2 == 0 => {
                if w.is_some() {
                    if v == 0 {
                        p.wake = None
                    } else if p.wake.is_none() {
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
        let value = *reg;
        if a == 0x40007000 && w.is_some() {
            if asleep && !p.flash_asleep() {
                self.program.wake();
            }
            self.update_pvd();
        }
        Ok(value)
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

// DS table 3-4 and RM §§2.4, 7.4. An excursion inside the hysteresis band retains PVD0.
#[test]
fn pvd_thresholds() {
    for (pls, low) in [2100, 2300, 3000, 4000].into_iter().enumerate() {
        let mut s = crate::System::default();
        s.bus.flash[..4].copy_from_slice(&0x10500073u32.to_le_bytes());
        s.set_pvd_mv(5000);
        for (a, v) in [
            (0x4002101c, PWREN),
            (0x40007000, (pls as u32) << 5),
            (0x40010400, 1 << 26),
            (0x40010408, 1 << 26),
            (0x4001040c, 1 << 26),
        ] {
            s.bus.access(a, 4, Some(v)).unwrap();
        }
        s.run_until(60).unwrap();
        for (mv, flag, edge) in [
            (low + 10, 0, 0),
            (low - 1, 4, 1),
            (low + 10, 4, 0),
            (low + 21, 0, 1),
        ] {
            s.set_pvd_mv(mv);
            assert_eq!(s.bus.access(0x40007004, 4, None).unwrap(), flag);
            assert_eq!(s.bus.access(0x40010414, 4, None).unwrap(), edge << 26);
            s.bus.access(0x40010414, 4, Some(1 << 26)).unwrap();
            s.bus.schedule(&mut s.hart.pfic).unwrap();
            s = crate::System::from_state(&s.save_state().unwrap()).unwrap();
        }
    }
}

impl crate::System {
    /// Set only the voltage monitor input. ADC reference and reset are independent.
    pub fn set_pvd_mv(&mut self, mv: u32) {
        self.bus.power.mv = mv;
        self.bus.update_pvd();
        self.bus.external_change(&mut self.hart.pfic);
    }
}
