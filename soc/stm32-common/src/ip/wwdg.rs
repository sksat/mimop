use crate::ip::iwdg::Phase;
use serde::{Deserialize, Serialize};
pub const CR: u32 = 0;
pub const CFR: u32 = 4;
pub const SR: u32 = 8;
pub const WDGA: u32 = 1 << 7;
const T: u32 = 0x7f;
const T6: u32 = 1 << 6;
const EWI: u32 = 1 << 9;
const EWIF: u32 = 1;
const PCLK_DIV: u64 = 4096;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    wide: bool,
}
impl Profile {
    fn shift(self) -> u32 {
        if self.wide { 11 } else { 7 }
    }
    fn mask(self) -> u32 {
        (if self.wide { 7 } else { 3 }) << self.shift()
    }
}
pub const F1: Profile = Profile { wide: false };
pub const F4: Profile = F1;
pub const L4: Profile = F1;
pub const G0: Profile = Profile { wide: true };
pub const H7: Profile = G0;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wwdg {
    profile: Profile,
    phase: Phase,
    div_phase: u64,
    cr: u32,
    cfr: u32,
    sr: u32,
    pub expired: bool,
}
impl Wwdg {
    pub fn new(profile: Profile) -> Self {
        Self {
            profile,
            phase: Phase::new(),
            div_phase: 0,
            cr: T,
            cfr: T,
            sr: 0,
            expired: false,
        }
    }
    pub fn clock(&mut self, now: u64, hz: u32, pclk: u32) {
        self.sync(now);
        self.phase.clock(hz, pclk)
    }
    fn divider(&self) -> u64 {
        PCLK_DIV << ((self.cfr & self.profile.mask()) >> self.profile.shift())
    }
    fn edges(&self) -> u64 {
        u64::from((self.cr & T).saturating_sub(T6).max(1)) * self.divider() - self.div_phase
    }
    pub fn deadline(&self) -> Option<u64> {
        if self.cr & WDGA == 0 || self.expired {
            return None;
        }
        self.phase.due(self.edges())
    }
    pub fn sync(&mut self, now: u64) {
        let elapsed = self.phase.advance(now);
        if self.cr & WDGA == 0 || self.expired {
            return;
        }
        let period = self.divider();
        let ticks = (elapsed + self.div_phase) / period;
        if elapsed >= self.edges() {
            if self.cr & T > T6 {
                self.sr = EWIF
            }
            self.expired = ticks > u64::from((self.cr & T).saturating_sub(T6));
        }
        self.div_phase = (elapsed + self.div_phase) % period;
        self.cr = self.cr.saturating_sub(ticks.min(T as u64) as u32);
    }
    pub fn irq(&self) -> bool {
        self.sr != 0 && self.cfr & EWI != 0
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            CR => self.cr,
            CFR => self.cfr,
            SR => self.sr,
            _ => 0,
        }
    }
    pub fn write(&mut self, off: u32, value: u32, lanes: u32) {
        match off {
            CR if lanes & T != 0 => {
                let next = (self.cr & WDGA) | (value & (WDGA | T));
                self.expired |= (self.cr & WDGA != 0 && (self.cr & T) > (self.cfr & T))
                    || (next & WDGA != 0 && next & T6 == 0);
                self.cr = next;
            }
            CFR => {
                self.cfr = crate::ip::merge(self.cfr, value, lanes, T | self.profile.mask() | EWI)
                    | (self.cfr & EWI);
                self.div_phase %= self.divider();
            }
            SR => self.sr &= value | !lanes,
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn early_warning_and_falling_t6() {
        for p in [F1, F4, G0, L4, H7] {
            let mut w = Wwdg::new(p);
            w.clock(0, 2, 1);
            w.write(CFR, EWI | T | p.mask(), !0);
            w.write(CR, WDGA | 65, !0);
            let period = 8192 << if p.wide { 7 } else { 3 };
            assert_eq!(w.deadline(), Some(period));
            w.sync(period - 1);
            assert_eq!(w.read(CR), WDGA | 65);
            w.sync(period);
            assert!(w.irq());
            assert_eq!(w.read(CR), WDGA | T6);
            w.write(SR, 0, !0);
            assert!(!w.irq());
            w.clock(period, 2, 0);
            assert_eq!(w.deadline(), None);
            w.clock(period + 7, 2, 1);
            w.sync(period * 2 + 7);
            assert!(w.expired);
        }
    }
    #[test]
    fn early_feed_and_zero_t6() {
        for value in [63, 127] {
            let mut w = Wwdg::new(F1);
            w.write(CFR, T6, !0);
            w.write(CR, WDGA | T, !0);
            assert!(!w.expired);
            w.write(CR, value, !0);
            assert!(w.expired);
        }
    }
}
