//! Voltage scaling and low-power run (RM0351 Rev 9 §5).
use essiun_core::time::Tick;
use essiun_st_ip::merge;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Pwr {
    regs: [u32; 24],
    due: Option<Tick>,
}
impl Default for Pwr {
    fn default() -> Self {
        let mut regs = [0; 24];
        regs[0] = 0x200;
        regs[2] = 0x8000;
        Self { regs, due: None }
    }
}
impl Pwr {
    pub fn read(&self, off: u32) -> u32 {
        self.regs.get((off / 4) as usize).copied().unwrap_or(0)
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.due
    }
    pub fn sync(&mut self, now: Tick) {
        if self.due.is_some_and(|t| t <= now) {
            self.due = None;
            self.regs[5] = (self.regs[0] >> 5) & 512;
        }
    }
    fn mask(off: u32) -> u32 {
        match off {
            0 => 0x4707,
            4 => 0x6ff,
            8 => 0x851f,
            12 => 0x31f,
            0x20..=0x54 => 65535,
            0x58 | 0x5c => 3,
            _ => 0,
        }
    }
    pub(crate) fn valid(&self, now: Tick) -> bool {
        self.regs.iter().enumerate().all(|(i, v)| {
            let mask = if i == 5 {
                0x600
            } else {
                Self::mask(i as u32 * 4)
            };
            v & !mask == 0
        }) && match self.due {
            None => self.regs[5] == (self.regs[0] >> 5) & 512,
            Some(t) => t > now && t.0 - now.0 <= 8,
        }
    }
    pub(crate) fn write(&mut self, off: u32, v: u32, lanes: u32, now: Tick) {
        let mask = Self::mask(off);
        if mask == 0 {
            return;
        }
        let old = self.read(off);
        let next = merge(old, v, lanes, mask);
        self.regs[off as usize / 4] = next;
        if off == 0 && (old ^ next) & 0x4600 != 0 {
            if (old ^ next) & 0x600 != 0 {
                self.regs[5] |= 1024;
            }
            self.due = Some(Tick(now.0.saturating_add(8)));
        }
    }
    /// RM0351 Rev 9 §3.3.3 Table 12. Wait states constrain HCLK after HPRE.
    pub(crate) fn check(&self, sys: u32, hclk: u32, acr: u32) -> Option<&'static str> {
        if self.regs[0] & 0x4000 != 0 && sys > 2_000_000 {
            return Some("STM32L476 LPR requires SYSCLK <= 2 MHz");
        }
        let limits = match self.regs[0] >> 9 & 3 {
            1 => [16, 32, 48, 64, 80],
            2 => [6, 12, 18, 26, 26],
            _ => return Some("STM32L476 invalid VOS range"),
        };
        if sys > limits[4] * 1_000_000 {
            return Some("STM32L476 SYSCLK exceeds VOS range limit");
        }
        (hclk > limits[(acr as usize & 7).min(4)] * 1_000_000)
            .then_some("STM32L476 FLASH ACR LATENCY insufficient for HCLK and VOS")
    }
}
