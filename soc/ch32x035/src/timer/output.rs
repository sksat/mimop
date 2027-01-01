//! Output gates, break input and complementary PWM timing (RM §§12.3.7–8).
use super::*;

const MOE: u32 = 0x8000;
const AOE: u32 = 0x4000;
const BKP: u32 = 0x2000;
const BKE: u32 = 0x1000;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Output {
    pub(super) idle: u32,
    written: bool,
    pending: Option<u32>,
    brake: bool,
    reference: [bool; 3],
    delay: [u16; 3],
}

impl Timer {
    pub(super) fn output_valid(&self, general: bool) -> bool {
        self.bdtr <= 65535
            && self.out.idle & !0x7f3d == 0
            && self.out.pending.is_none_or(|bits| bits & !(BKE | BKP) == 0)
            && self.out.delay.iter().all(|&d| d <= 4032)
            && (!general || self.bdtr == 0 && self.out == Output::default())
    }
    pub fn brake_irq(&self) -> bool {
        self.flags & self.enable & BIF != 0
    }
    pub fn active_high_break(&self) -> bool {
        self.bdtr & BKP != 0
    }
    pub fn braking(&self) -> bool {
        self.bdtr & BKE != 0
    }
    pub fn brake_pin(&mut self, high: bool) -> bool {
        let active = self.braking() && high == (self.bdtr & BKP != 0);
        let changed = active && self.bdtr & MOE != 0;
        if active && !self.out.brake {
            self.trip();
        }
        self.out.brake = active;
        changed
    }
    pub(crate) fn trip(&mut self) {
        self.bdtr &= !MOE;
        self.flags |= BIF;
    }
    pub(super) fn auto_output(&mut self) {
        if self.bdtr & AOE != 0 && !self.out.brake {
            self.bdtr |= MOE;
        }
    }
    pub(super) fn protected_write(&mut self, a: u32, v: u32) -> u32 {
        let lock = self.bdtr >> 8 & 3;
        match a {
            4 if lock != 0 => self.out.idle & 0x7f00 | v & 0xff,
            24 | 28 if lock == 3 => {
                let old = self.mode[((a - 24) / 4) as usize];
                let mask = (if old & 3 == 0 { 0x78 } else { 0 })
                    | (if old & 0x300 == 0 { 0x7800 } else { 0 });
                old & mask | v & !mask
            }
            32 if lock >= 2 => self.ccer & 0x2aaa | v & !0x2aaa,
            68 => {
                let mask = match lock {
                    0 if !self.out.written => 0,
                    0 => 0x300,
                    1 => 0x73ff,
                    _ => 0x7fff,
                };
                self.out.written = true;
                let mut new = self.bdtr & mask | v & !mask;
                if self.out.brake {
                    new &= !MOE;
                }
                if (new ^ self.bdtr) & (BKP | BKE) != 0 {
                    self.out.pending = Some(new & (BKP | BKE));
                    new = (new & !(BKP | BKE)) | (self.bdtr & (BKP | BKE));
                }
                new
            }
            _ => v,
        }
    }
    fn dead_time(&self) -> u16 {
        let dt = self.bdtr as u8 as u16;
        let ticks = match dt {
            0..=127 => dt,
            128..=191 => (64 + (dt & 63)) * 2,
            192..=223 => (32 + (dt & 31)) * 8,
            _ => (32 + (dt & 31)) * 16,
        };
        ticks << ((self.ctl >> 8) & 3)
    }
    pub(super) fn reference(&self, c: usize) -> bool {
        let active =
            self.count < self.compare[c] || self.ctl & DIR != 0 && self.count == self.compare[c];
        active ^ (self.mode(c) >> 4 == 7)
    }
    pub(super) fn refresh(&mut self) {
        for c in 0..3 {
            let level = self.reference(c);
            if self.out.reference[c] != level {
                self.out.reference[c] = level;
                self.out.delay[c] = if (self.ccer >> (c * 4)) & 5 == 5 {
                    self.dead_time()
                } else {
                    0
                };
            }
        }
    }
    pub(super) fn timed(&self) -> bool {
        self.ccer & 0x444 != 0 || self.out.pending.is_some()
    }
    pub(super) fn output_due(&self) -> u64 {
        if self.out.pending.is_some() {
            return 1;
        }
        self.out
            .delay
            .iter()
            .copied()
            .filter(|&v| v != 0)
            .min()
            .map_or(u64::MAX, u64::from)
    }
    pub(super) fn elapse(&mut self, cycles: u64) {
        if let Some(bits) = self.out.pending.take() {
            self.bdtr = self.bdtr & !(BKP | BKE) | bits;
            self.out.brake = false;
        }
        for delay in &mut self.out.delay {
            *delay = delay.saturating_sub(cycles.min(u16::MAX as u64) as u16);
        }
    }
    pub fn output(&self, c: usize, advanced: bool) -> Option<bool> {
        self.pin_output(c, advanced, false)
    }
    pub fn pin_output(&self, c: usize, advanced: bool, n: bool) -> Option<bool> {
        let flags = self.ccer >> (c * 4);
        let m = self.mode(c);
        if self.ctl & (CEN | OE_MODE) == OE_MODE || m & 3 != 0 || m >> 4 < 6 {
            return None;
        }
        if flags & (if n { 4 } else { 1 }) == 0 {
            return (c < 3 && self.bdtr & 0x8800 == 0x8800 && flags & 5 != 0)
                .then_some(flags & (if n { 8 } else { 2 }) != 0);
        }
        if advanced && self.bdtr & MOE == 0 {
            return (self.bdtr & 0x400 != 0)
                .then_some(self.out.idle & (1 << (8 + 2 * c + n as usize)) != 0);
        }
        let delayed = c < 3 && flags & 5 == 5 && self.out.delay[c] != 0;
        Some(((self.reference(c) ^ n) && !delayed) ^ (flags & (if n { 8 } else { 2 }) != 0))
    }
}
