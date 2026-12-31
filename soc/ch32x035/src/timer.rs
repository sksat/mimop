//! CH32 upcounter with buffered prescaler and independent update/CC lines.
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
    mode: [u32; 2],
    ccer: u32,
    bdtr: u32,
    shadow: [u32; 4],
    reload: u32,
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
            mode: [0; 2],
            ccer: 0,
            bdtr: 0,
            shadow: [0; 4],
            reload: 65535,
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
    pub fn general() -> Self {
        Self {
            ctl: 0,
            ..Self::default()
        }
    }
    fn mode(&self, c: usize) -> u32 {
        (self.mode[c / 2] >> (8 * (c % 2))) & 255
    }
    fn latch(&mut self) {
        self.compare = self.shadow;
        self.arr = self.reload;
        self.div = self.psc as u64 + 1;
    }
    pub fn enabled(&self) -> bool {
        self.ccer & 0x1111 != 0
    }
    pub fn capture(&mut self, c: usize, high: bool) {
        let cfg = self.ccer >> (4 * c);
        if self.mode(c) == 1 && cfg & 1 != 0 && high == (cfg & 2 == 0) {
            let bit = CC1IF << c;
            if self.flags & bit != 0 {
                self.flags |= bit << 8;
            }
            self.flags |= bit;
            self.compare[c] = self.count;
            self.shadow[c] = self.count;
        }
    }
    pub fn output(&self, c: usize, advanced: bool) -> Option<bool> {
        let flags = self.ccer >> (4 * c);
        let m = self.mode(c) >> 4;
        if self.ctl & (CEN | OE_MODE) == OE_MODE
            || flags & 1 == 0
            || advanced && self.bdtr & 0x8000 == 0
            || m < 6
        {
            return None;
        }
        Some((self.count < self.compare[c]) ^ (m == 7) ^ (flags & 2 != 0))
    }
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
    pub fn advance(&mut self, mut cycles: u64, general: bool) {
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
                    self.latch();
                }
                for (i, &v) in self
                    .compare
                    .iter()
                    .enumerate()
                    .take(if general { 2 } else { 4 })
                {
                    if self.count == v && self.mode(i) != 1 {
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
    pub fn access(&mut self, i: usize, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        let general = i == 2;
        let channels = if general { 0x33 } else { 0x3333 };
        let mask = if general { 7 } else { 31 };
        let reg = match a {
            24 | 28
                if (!general || a == 24)
                    && v <= 65535
                    && [v & 255, v >> 8]
                        .iter()
                        .all(|m| matches!(*m, 0 | 1 | 8 | 0x60 | 0x68 | 0x70 | 0x78)) =>
            {
                &mut self.mode[((a - 24) / 4) as usize]
            }
            32 if v & !channels == 0 => &mut self.ccer,
            68 if !general && v & !0x8000 == 0 => &mut self.bdtr,

            CTLR1 if (!general || v & OE_MODE == 0) && v & !(CEN | URS | 128 | OE_MODE) == 0 => {
                &mut self.ctl
            }
            DMAINTENR if v & !mask == 0 => &mut self.enable,
            INTFR => {
                if w.is_some() {
                    self.flags &= v
                }
                return Ok(self.flags);
            }
            SWEVGR if v == UG => {
                self.count = 0;
                self.phase = 0;
                self.latch();
                if self.ctl & URS == 0 {
                    self.flags |= UIF
                }
                return Ok(0);
            }
            CNT if v <= self.arr => &mut self.count,
            PSC => &mut self.psc,
            ATRLR if w.is_none() || self.ctl & 128 != 0 || v >= self.count => {
                if w.is_some() && self.ctl & 128 == 0 {
                    self.arr = v & 65535;
                }
                &mut self.reload
            }
            CH1CVR | CH2CVR | CH3CVR | CH4CVR if v <= 65535 && (!general || a <= 56) => {
                let c = ((a - CH1CVR) / 4) as usize;
                if self.mode(c) == 1 {
                    if w.is_some() {
                        return Err(format!("TIM{} capture register is read only", i + 1));
                    }
                    self.flags &= !(CC1IF << c);
                }
                if w.is_some() && self.mode(c) & 8 == 0 {
                    self.compare[c] = v;
                }
                &mut self.shadow[c]
            }
            _ => return Err(format!("unsupported TIM{} +{a:#x} value {v:#x}", i + 1)),
        };
        if let Some(val) = w {
            *reg = val & 65535
        }
        Ok(*reg)
    }
}

impl Timer {
    pub(crate) fn valid_state(&self) -> bool {
        self.ctl & !(CEN | URS | 128 | OE_MODE) == 0
            && self.flags & !(UIF | CC_FLAGS | (CC_FLAGS << 8)) == 0
            && self.enable & !(UIF | CC_FLAGS) == 0
            && self.count <= self.arr
            && self.arr <= 65535
            && self.reload <= 65535
            && self.shadow.iter().all(|&v| v <= 65535)
            && self.psc <= 65535
            && self.compare.iter().all(|&v| v <= 65535)
            && (1..=65536).contains(&self.div)
            && self.phase < self.div
    }
}
