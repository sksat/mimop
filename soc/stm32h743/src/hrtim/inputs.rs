//! RM0433 §§37.5.53, 37.5.58–59. Schedule samples only during a transition.
use super::*;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Filter {
    pub(super) level: bool,
    raw: bool,
    samples: u8,
    pub(super) next: Option<u64>,
}

impl Filter {
    pub(super) fn sample(
        &mut self,
        at: u64,
        clock: u64,
        divider: u32,
        code: u32,
        raw: bool,
    ) -> bool {
        const COUNT: [u8; 16] = [1, 2, 4, 8, 6, 8, 6, 8, 6, 8, 5, 6, 8, 5, 6, 8];
        const SHIFT: [u32; 16] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 4, 5, 5, 5];
        let index = (code & 15) as usize;
        self.raw = raw;
        if code == 0 {
            self.next = None;
            self.samples = 0;
            return std::mem::replace(&mut self.level, raw) != raw;
        }
        if self.next == Some(at) {
            self.next = None;
            if raw == self.level {
                self.samples = 0;
            } else {
                self.samples += 1;
                if self.samples == COUNT[index] {
                    self.samples = 0;
                    self.level = raw;
                    return true;
                }
            }
        }
        if self.next.is_none() && raw != self.level && clock != 0 {
            let period = clock << (SHIFT[index] + if code < 4 { 0 } else { divider });
            self.next = at.checked_add(period - at % period);
        }
        false
    }
}
impl Hrtim {
    pub(crate) fn fault_inputs(&mut self, at: Tick, pins: [Option<bool>; 4]) {
        self.sync(at);
        for i in 0..5 {
            let cfg = self.flt[i / 4] >> (8 * (i % 4));
            let level = pins.get(i).copied().flatten();
            let raw = cfg & 5 == 1 && level == Some(cfg & 2 != 0);
            self.fault_sample(i, raw);
        }
    }

    fn fault_sample(&mut self, i: usize, raw: bool) {
        let cfg = self.flt[i / 4] >> (8 * (i % 4));
        let code = if cfg & 1 == 0 { 0 } else { cfg >> 3 & 15 };
        let f = &mut self.faults[i];
        if f.sample(self.anchor, self.clock, self.flt[1] >> 24 & 3, code, raw) && f.level {
            self.isr |= 1 << i;
            self.apply_faults();
        }
    }
    pub(super) fn sample_due(&mut self) {
        for i in 0..5 {
            if self.faults[i].next == Some(self.anchor) {
                self.fault_sample(i, self.faults[i].raw);
            }
        }
    }
    pub(super) fn apply_faults(&mut self) {
        let active = self
            .faults
            .iter()
            .enumerate()
            .fold(0, |mask, (i, f)| mask | (u32::from(f.level) << i));
        for (i, u) in self.units[1..].iter().enumerate() {
            if self.system_fault || active & u.regs[26] != 0 {
                for ch in 0..2 {
                    if u.regs[25] & (48 << (16 * ch)) != 0 {
                        self.faulted |= 1 << (2 * i + ch);
                    }
                }
            }
        }
        self.outputs &= !self.faulted;
    }
    pub(super) fn write_filter(&mut self, index: usize, value: u32) -> Result<(), &'static str> {
        let old = self.flt[index];
        let mut new = old;
        if index == 1 {
            if (old ^ value) & 0x3000000 != 0 && (self.flt[0] & 0x01010101 != 0 || old & 1 != 0) {
                return Err("HRTIM live fault divider change");
            }
            new = value & 0x3000000 | old & 255;
        }
        for i in 0..if index == 0 { 4 } else { 1 } {
            let shift = i * 8;
            if old & (128 << shift) != 0 {
                continue;
            }
            let mask = if old & (1 << shift) == 0 { 255 } else { 129 } << shift;
            new = new & !mask | value & mask;
        }
        self.flt[index] = new;
        for i in 0..5 {
            if self.flt[i / 4] & (1 << (8 * (i % 4))) == 0 {
                self.faults[i] = Filter::default();
            }
        }
        Ok(())
    }
}
