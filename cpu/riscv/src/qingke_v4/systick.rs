const STE: u32 = 1;
const STIE: u32 = 2;
const STCLK: u32 = 4;
const STRE: u32 = 8;
const MODE: u32 = 16;
const INIT: u32 = 32;
const SWIE: u32 = 1 << 31;
#[derive(serde::Serialize, serde::Deserialize, Default, Clone, Debug, PartialEq, Eq)]
/// QingKe system counter and compare unit.
pub struct SysTick {
    ctl: u32,
    flag: bool,
    count: u64,
    cmp: u64,
    phase: u64,
}

impl SysTick {
    /// Whether the counter interrupt is asserted.
    pub fn irq(&self) -> bool {
        self.flag && self.ctl & STIE != 0
    }

    /// Whether the software interrupt is asserted.
    pub fn software(&self) -> bool {
        self.ctl & SWIE != 0
    }

    fn div(&self) -> u64 {
        if self.ctl & STCLK == 0 { 8 } else { 1 }
    }

    fn down(&self) -> bool {
        self.ctl & MODE != 0
    }

    fn initial(&self) -> u64 {
        if self.down() { self.cmp } else { 0 }
    }

    /// HCLK cycles until the next counter event, or u64::MAX if idle.
    pub fn next(&self) -> u64 {
        if self.ctl & STE == 0 {
            return u64::MAX;
        }
        let n = if self.down() {
            self.count
        } else {
            self.cmp.wrapping_sub(self.count)
        };
        if n == 0 {
            return u64::MAX;
        }
        n.saturating_mul(self.div()) - self.phase
    }

    /// Apply elapsed HCLK cycles.
    pub fn advance(&mut self, mut cycles: u64) {
        if self.ctl & STE == 0 {
            return;
        }
        while cycles > 0 {
            let due = self.next();
            let span = cycles.min(due);
            cycles -= span;
            let ticks = (span + self.phase) / self.div();
            self.phase = (span + self.phase) % self.div();
            self.count = if self.down() {
                self.count.wrapping_sub(ticks)
            } else {
                self.count.wrapping_add(ticks)
            };
            if span == due {
                self.flag = true;
                if self.ctl & STRE != 0 {
                    self.count = self.initial()
                }
            }
        }
    }

    /// Read or write a register or memory location in little-endian order.
    pub fn access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        Ok(match a {
            0 => {
                if let Some(v) = w {
                    if v & !(SWIE | 63) != 0 {
                        return Err(format!("SysTick CTLR {v:#x}"));
                    }
                    self.ctl = v & !INIT;
                    self.phase %= self.div();
                    if v & INIT != 0 {
                        self.count = self.initial();
                        self.phase = 0
                    }
                }
                self.ctl
            }
            4 => {
                if w.is_some_and(|v| v & 1 == 0) {
                    self.flag = false
                }
                self.flag as u32
            }
            8 | 12 | 16 | 20 => {
                let shift = (a & 4) * 8;
                let reg = if a < 16 {
                    &mut self.count
                } else {
                    &mut self.cmp
                };
                if let Some(v) = w {
                    *reg = (*reg & !((u32::MAX as u64) << shift)) | ((v as u64) << shift)
                }
                (*reg >> shift) as u32
            }
            _ => return Err(format!("unsupported SysTick +{a:#x}")),
        })
    }
}

impl SysTick {
    /// Check the prescaler remainder and writable control bits.
    pub fn valid_state(&self) -> bool {
        self.phase < self.div() && self.ctl & !(STE | STIE | STCLK | STRE | MODE | SWIE) == 0
    }
}
