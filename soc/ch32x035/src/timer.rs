//! TIM2 upcounter with buffered prescaler and independent update/CC lines.
pub(super) const CH1CVR: u32 = 52;
pub(super) const CH2CVR: u32 = 56;
pub(super) const CH3CVR: u32 = 60;
pub(super) const CH4CVR: u32 = 64;
const CC1IF: u32 = 2;
const CC_FLAGS: u32 = 0x1e;
const CEN: u32 = 1;
const URS: u32 = 4;
const UIF: u32 = 1;
const OE_MODE: u32 = 1 << 13;
const CTLR1: u32 = 0;
const DMAINTENR: u32 = 0xc;
const INTFR: u32 = 0x10;
const SWEVGR: u32 = 0x14;
const CNT: u32 = 0x24;
const PSC: u32 = 0x28;
const ATRLR: u32 = 0x2c;
const UG: u32 = 1;
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Timer {
    ctl: u32,
    psc: u32,
    div: u64,
    phase: u64,
    count: u32,
    arr: u32,
    compare: [u32; 4],
    flags: u32,
    enable: u32,
}

impl Default for Timer {
    fn default() -> Self {
        Self {
            ctl: OE_MODE,
            psc: 0,
            div: 1,
            phase: 0,
            count: 0,
            arr: 65535,
            compare: [0; 4],
            flags: 0,
            enable: 0,
        }
    }
}

impl Timer {
    /// HCLK cycles until the next counter event, or u64::MAX if idle.
    pub fn next(&self) -> u64 {
        if self.ctl & CEN == 0 {
            return u64::MAX;
        }
        let mut ticks = self.arr + 1 - self.count;
        for &c in &self.compare {
            if c > self.count && c <= self.arr {
                ticks = ticks.min(c - self.count)
            }
        }
        ticks as u64 * self.div - self.phase
    }

    /// Apply elapsed HCLK cycles.
    pub fn advance(&mut self, mut cycles: u64) {
        if self.ctl & CEN == 0 {
            return;
        }
        while cycles > 0 {
            let due = self.next();
            let span = cycles.min(due);
            cycles -= span;
            self.phase += span;
            self.count += (self.phase / self.div) as u32;
            self.phase %= self.div;
            if span == due {
                if self.count > self.arr {
                    self.count = 0;
                    self.flags |= UIF;
                    self.div = self.psc as u64 + 1;
                }
                for (i, &v) in self.compare.iter().enumerate() {
                    if self.count == v {
                        self.flags |= CC1IF << i
                    }
                }
            }
        }
    }

    pub fn irqs(&self) -> (bool, bool) {
        let pending = self.flags & self.enable;
        (pending & UIF != 0, pending & CC_FLAGS != 0)
    }

    /// Read or write a register or memory location in little-endian order.
    pub fn access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        let reg = match a {
            CTLR1 if v & !(CEN | URS | OE_MODE) == 0 => &mut self.ctl,
            DMAINTENR if v & !(UIF | CC_FLAGS) == 0 => &mut self.enable,
            INTFR => {
                if w.is_some() {
                    self.flags &= v
                }
                return Ok(self.flags);
            }
            SWEVGR if v == UG => {
                self.count = 0;
                self.phase = 0;
                self.div = self.psc as u64 + 1;
                if self.ctl & URS == 0 {
                    self.flags |= UIF
                }
                return Ok(0);
            }
            CNT if v <= self.arr => &mut self.count,
            PSC => &mut self.psc,
            ATRLR if w.is_none() || v >= self.count => &mut self.arr,
            CH1CVR | CH2CVR | CH3CVR | CH4CVR if v <= 65535 => {
                &mut self.compare[((a - CH1CVR) / 4) as usize]
            }
            _ => return Err(format!("unsupported TIM2 +{a:#x} value {v:#x}")),
        };
        if let Some(val) = w {
            *reg = val & 65535
        }
        Ok(*reg)
    }
}

impl Timer {
    pub(crate) fn valid_state(&self) -> bool {
        self.ctl & !(CEN | URS | OE_MODE) == 0
            && (self.flags | self.enable) & !(UIF | CC_FLAGS) == 0
            && self.count <= self.arr
            && self.arr <= 65535
            && self.psc <= 65535
            && self.compare.iter().all(|&v| v <= 65535)
            && (1..=65536).contains(&self.div)
            && self.phase < self.div
    }
}
