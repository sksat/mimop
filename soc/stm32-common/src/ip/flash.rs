//! One outstanding flash operation. Array writes become visible at completion.
use mimop_core::time::Tick;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Operation {
    pub due: Tick,
    start: usize,
    len: usize,
    data: Option<u64>,
}
impl Operation {
    pub fn new(now: Tick, hz: u32, us: u64, start: usize, len: usize, data: Option<u64>) -> Self {
        let ticks = (u64::from(hz) * us).div_ceil(1_000_000).max(1);
        Self {
            due: Tick(now.0.saturating_add(ticks)),
            start,
            len,
            data,
        }
    }
    pub fn overlaps(&self, start: usize, end: usize) -> bool {
        self.start < end && self.start.saturating_add(self.len) > start
    }
    pub fn apply(self, flash: &mut [u8]) {
        let Some(dst) = flash.get_mut(self.start..self.start.saturating_add(self.len)) else {
            return;
        };
        if let Some(value) = self.data {
            for (byte, bits) in dst.iter_mut().zip(value.to_le_bytes()) {
                *byte &= bits;
            }
        } else {
            dst.fill(255)
        }
    }
}

/// RM0444 §3 and RM0351 §3. G071RB single bank or L476RG with DBANK set.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DoubleWord {
    cr: u32,
    sr: u32,
    key: u8,
    first: Option<(usize, u32)>,
    pending: Option<Operation>,
    #[serde(skip)]
    pub changed: bool,
}
impl Default for DoubleWord {
    fn default() -> Self {
        Self {
            cr: 0xc0000000,
            sr: 0,
            key: 0,
            first: None,
            pending: None,
            changed: false,
        }
    }
}
impl DoubleWord {
    pub fn deadline(&self) -> Option<Tick> {
        self.pending.as_ref().map(|op| op.due)
    }
    pub fn waits(&self, pc: u32, len: usize) -> bool {
        let i = (pc & !0x08000000) as usize;
        let bank = i & !0x7ffff;
        i < len
            && self
                .pending
                .as_ref()
                .is_some_and(|op| op.overlaps(bank, bank + 0x80000))
    }
    pub fn complete(&mut self, now: Tick, flash: &mut [u8]) {
        if self.deadline().is_some_and(|t| t <= now) {
            self.pending.take().unwrap().apply(flash);
            self.changed = true;
            self.sr = (self.sr & !65536) | 1;
        }
    }
    pub fn irq(&self) -> bool {
        self.sr & 1 != 0 && self.cr & (1 << 24) != 0
            || self.sr & 0x3fa != 0 && self.cr & (1 << 25) != 0
    }
    pub fn read(&self, o: u32) -> u32 {
        match o {
            16 => self.sr,
            20 => self.cr,
            _ => 0,
        }
    }
    pub fn write(
        &mut self,
        o: u32,
        v: u32,
        lanes: u32,
        now: Tick,
        hz: u32,
        len: usize,
    ) -> Option<&'static str> {
        let dual = len == 0x100000;
        if self.pending.is_some() {
            return None;
        }
        match o {
            8 => {
                self.key = match (self.key, v, lanes) {
                    (0, 0x45670123, u32::MAX) if self.cr >> 31 != 0 => 1,
                    (1, 0xcdef89ab, u32::MAX) => {
                        self.cr &= !(1 << 31);
                        0
                    }
                    _ => 2,
                }
            }
            16 => self.sr &= !(v & lanes & 0xc3fb),
            20 if self.cr >> 31 == 0 => {
                if v & lanes & 0x38020000 != 0 {
                    return Some("FLASH option programming or reload");
                }
                if v & lanes & 0x40000 != 0 {
                    return Some("FLASH fast row programming");
                }
                if !dual && v & lanes & 0x8800 != 0 {
                    return Some("FLASH bank 2 on G071RB");
                }
                self.cr = crate::ip::merge(self.cr, v, lanes, 0x83008fff);
                if self.cr & 0x80000001 != 1 && self.first.take().is_some() {
                    self.sr |= 128
                }
                if v & lanes & 65536 != 0 {
                    let bank = if dual { 0x80000 } else { len };
                    let page = ((self.cr >> 3) & 255) as usize;
                    let (i, n, us) = match self.cr & 0x8007 {
                        2 if page < bank / 2048 => (
                            page * 2048 + if self.cr & 2048 != 0 { bank } else { 0 },
                            2048,
                            22000,
                        ),
                        4 => (0, bank, 22000),
                        0x8000 if dual => (bank, bank, 22000),
                        0x8004 if dual => (0, len, 22000),
                        _ => {
                            self.sr |= 128;
                            return None;
                        }
                    };
                    self.pending = Some(Operation::new(now, hz, us, i, n, None));
                    self.sr |= 65536;
                }
            }
            20 => {}
            _ => return Some("FLASH option or protection register"),
        }
        None
    }
    // Standard programming requires consecutive low/high words in one aligned cell.
    pub fn store(&mut self, i: usize, n: usize, v: u32, now: Tick, hz: u32, flash: &[u8]) {
        let first = self.first.take();
        if self.cr & 0x80000007 != 1 || self.pending.is_some() {
            self.sr |= 128
        } else if n != 4 {
            self.sr |= 64
        } else if let Some((j, lo)) = first {
            if j.checked_add(4) != Some(i) {
                self.sr |= 128;
                return;
            }
            let value = u64::from(lo) | (u64::from(v) << 32);
            if value != 0 && flash[j..j + 8] != [255; 8] {
                self.sr |= 8;
                return;
            }
            self.pending = Some(Operation::new(now, hz, 82, j, 8, Some(value)));
            self.sr |= 65536;
        } else if i & 7 != 0 {
            self.sr |= 32
        } else {
            self.first = Some((i, v))
        }
    }
}
