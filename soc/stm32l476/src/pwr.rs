//! Voltage scaling and low-power run (RM0351 Rev 9 §5).
use mimop::time::Tick;
use mimop_stm32_common::ip::merge;
pub mod reg {
    pub const CR1: u32 = 0;
    pub const CR2: u32 = 4;
    pub const CR3: u32 = 8;
    pub const CR4: u32 = 12;
    pub const SR1: u32 = 0x10;
    pub const SCR: u32 = 0x18;
    pub const SR2: u32 = 0x14;
    pub const PUCRA: u32 = 0x20;
    pub const PDCRG: u32 = 0x54;
    pub const PUCRH: u32 = 0x58;
    pub const PDCRH: u32 = 0x5c;
}
pub mod bit {
    pub const LPMS: u32 = 7;
    pub const DBP: u32 = 1 << 8;
    pub const VOS_RANGE1: u32 = 1 << 9;
    pub const VOS: u32 = 3 << 9;
    pub const LPR: u32 = 1 << 14;
    pub const RRS: u32 = 1 << 8;
    pub const EIWUL: u32 = 1 << 15;
    pub const REGLPF: u32 = 1 << 9;
    pub const WUF: u32 = 0x1f;
    pub const VOSF: u32 = 1 << 10;
    pub const LATENCY: u32 = 7;
}
use {bit::*, reg::*};
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Pwr {
    regs: [u32; 24],
    due: Option<Tick>,
}
impl Default for Pwr {
    fn default() -> Self {
        let mut p = Self {
            regs: [0; 24],
            due: None,
        };
        *p.word(CR1) = VOS_RANGE1;
        *p.word(CR3) = EIWUL;
        p
    }
}
impl Pwr {
    pub(crate) fn standby_flags(&mut self, old: &Self) {
        *self.word(SR1) = old.read(SR1) | 256;
    }
    fn word(&mut self, off: u32) -> &mut u32 {
        &mut self.regs[off as usize / 4]
    }
    fn settled(&self) -> u32 {
        if self.read(CR1) & LPR != 0 { REGLPF } else { 0 }
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs.get((off / 4) as usize).copied().unwrap_or(0)
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.due
    }
    pub(crate) fn skip_stop(&mut self, dt: u64) {
        if let Some(due) = &mut self.due {
            due.0 = due.0.saturating_add(dt);
        }
    }
    pub(crate) fn wake_pin(&mut self, pin: usize, level: bool) {
        let mask = 1 << pin;
        if self.read(CR3) & mask != 0 && level == (self.read(CR4) & mask == 0) {
            *self.word(SR1) |= mask;
        }
    }
    pub fn sync(&mut self, now: Tick) {
        if self.due.is_some_and(|t| t <= now) {
            self.due = None;
            *self.word(SR2) = self.settled();
        }
    }
    fn mask(off: u32) -> u32 {
        match off {
            CR1 => LPMS | DBP | VOS | LPR,
            CR2 => 0x6ff,
            CR3 => EIWUL | RRS | 0x41f,
            CR4 => 0x31f,
            PUCRA..=PDCRG => 65535,
            PUCRH | PDCRH => 3,
            _ => 0,
        }
    }
    pub(crate) fn valid(&self, now: Tick) -> bool {
        self.regs.iter().enumerate().all(|(i, v)| {
            let mask = if i as u32 * 4 == SR1 {
                WUF | 256
            } else if i as u32 * 4 == SR2 {
                VOSF | REGLPF
            } else {
                Self::mask(i as u32 * 4)
            };
            v & !mask == 0
        }) && match self.due {
            None => self.read(SR2) == self.settled(),
            Some(t) => t > now && t.0 - now.0 <= 8,
        }
    }
    pub(crate) fn write(&mut self, off: u32, v: u32, lanes: u32, now: Tick) {
        if off == SCR {
            *self.word(SR1) &= !(v & lanes & (WUF | 256));
            return;
        }
        let mask = Self::mask(off);
        if mask == 0 {
            return;
        }
        let old = self.read(off);
        let next = merge(old, v, lanes, mask);
        *self.word(off) = next;
        if off == CR1 && (old ^ next) & (VOS | LPR) != 0 {
            if (old ^ next) & VOS != 0 {
                *self.word(SR2) |= VOSF;
            }
            self.due = Some(Tick(now.0.saturating_add(8)));
        }
    }
    /// RM0351 Rev 9 §3.3.3 Table 12. Wait states constrain HCLK after HPRE.
    /// Operating-limit violations for the current clocks, all of them, so
    /// warn mode records each kind. Reserved VOS and LATENCY encodings are
    /// unmodelled settings, not limits, and come back in `Err`.
    pub(crate) fn check(
        &self,
        sys: u32,
        hclk: u32,
        acr: u32,
    ) -> Result<Vec<&'static str>, &'static str> {
        let limits = match (self.read(CR1) & VOS) >> VOS.trailing_zeros() {
            1 => [16, 32, 48, 64, 80],
            2 => [6, 12, 18, 26, 26],
            _ => return Err("STM32L476 invalid VOS range"),
        };
        let Some(limit) = limits.get((acr & LATENCY) as usize) else {
            return Err("STM32L476 reserved FLASH ACR LATENCY");
        };
        let mut violations = vec![];
        if self.read(CR1) & LPR != 0 && sys > 2_000_000 {
            violations.push("STM32L476 LPR requires SYSCLK <= 2 MHz");
        }
        if sys > limits[4] * 1_000_000 {
            violations.push("STM32L476 SYSCLK exceeds VOS range limit");
        }
        if hclk > limit * 1_000_000 {
            violations.push("STM32L476 FLASH ACR LATENCY insufficient for HCLK and VOS");
        }
        Ok(violations)
    }
}
