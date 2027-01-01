use serde::{Deserialize, Serialize};
pub const KR: u32 = 0;
pub const PR: u32 = 4;
pub const RLR: u32 = 8;
pub const SR: u32 = 12;
pub const WINR: u32 = 16;
const START: u32 = 0xcccc;
const OPEN: u32 = 0x5555;
const FEED: u32 = 0xaaaa;
const MAX: u32 = 0xfff;
const PVU: u32 = 1;
const RVU: u32 = 2;
const WVU: u32 = 4;
const SYNC_EDGES: u64 = 5;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Profile {
    hz: u32,
    window: bool,
}
pub const F1: Profile = Profile {
    hz: 40000,
    window: false,
};
pub const F4: Profile = Profile {
    hz: 32000,
    window: false,
};
pub const G0: Profile = Profile {
    hz: 32000,
    window: true,
};
pub const L4: Profile = G0;
pub const H7: Profile = G0;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Phase {
    pub now: u64,
    hz: u32,
    rate: u32,
    frac: u64,
}
impl Phase {
    pub fn new() -> Self {
        Self {
            now: 0,
            hz: 1,
            rate: 0,
            frac: 0,
        }
    }
    pub fn clock(&mut self, hz: u32, rate: u32) {
        if hz != 0 {
            self.frac = self.frac * u64::from(hz) / u64::from(self.hz);
            self.hz = hz;
        }
        self.rate = if hz == 0 { 0 } else { rate };
    }
    pub fn advance(&mut self, now: u64) -> u64 {
        let total = u128::from(now.saturating_sub(self.now)) * u128::from(self.rate)
            + u128::from(self.frac);
        self.now = now;
        self.frac = (total % u128::from(self.hz)) as u64;
        (total / u128::from(self.hz)) as u64
    }
    pub fn due(&self, edges: u64) -> Option<u64> {
        if self.rate == 0 {
            return None;
        }
        self.now
            .checked_add((edges * u64::from(self.hz) - self.frac).div_ceil(u64::from(self.rate)))
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Iwdg {
    profile: Profile,
    phase: Phase,
    div_phase: u64,
    pr: u32,
    rlr: u32,
    win: u32,
    count: u32,
    pending: [u64; 3],
    open: bool,
    pub running: bool,
    pub expired: bool,
}
impl Iwdg {
    pub fn new(profile: Profile) -> Self {
        Self {
            profile,
            phase: Phase::new(),
            div_phase: 0,
            pr: 0,
            rlr: MAX,
            win: MAX,
            count: MAX,
            pending: [0; 3],
            open: false,
            running: false,
            expired: false,
        }
    }
    pub fn clock(&mut self, now: u64, hz: u32) {
        self.sync(now);
        self.phase.clock(hz, self.profile.hz)
    }
    fn divider(&self) -> u64 {
        4 << self.pr.min(6)
    }
    pub fn sync(&mut self, now: u64) {
        let edges = self.phase.advance(now);
        for left in &mut self.pending {
            *left = left.saturating_sub(edges)
        }
        if self.running {
            let n = edges + self.div_phase;
            self.div_phase = n % self.divider();
            let dec = n / self.divider();
            if dec > u64::from(self.count) {
                self.expired = true
            } else {
                self.count -= dec as u32
            }
        }
    }
    pub fn deadline(&self) -> Option<u64> {
        if self.expired {
            return None;
        }
        self.pending
            .iter()
            .copied()
            .filter(|&v| v != 0)
            .chain(
                self.running
                    .then(|| (u64::from(self.count) + 1) * self.divider() - self.div_phase),
            )
            .min()
            .and_then(|n| self.phase.due(n))
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            PR => self.pr,
            RLR => self.rlr,
            WINR if self.profile.window => self.win,
            SR => self
                .pending
                .iter()
                .zip([PVU, RVU, WVU])
                .filter_map(|(&n, flag)| (n != 0).then_some(flag))
                .sum(),
            _ => 0,
        }
    }
    /// RM0383 §20, KR reload cannot change a stopped, protected watchdog.
    pub fn inactive_reload(&self, v: u32) -> bool {
        !self.running && !self.open && self.pending == [0; 3] && v & 0xffff == FEED
    }
    pub fn write(&mut self, off: u32, value: u32, lanes: u32) {
        if off == KR {
            let key = value & lanes & 0xffff;
            self.open = key == OPEN;
            if key == START && !self.running {
                self.running = true;
                self.count = self.rlr;
            }
            if key == FEED && self.running {
                self.expired |= self.count > self.win;
                self.count = self.rlr;
            }
            return;
        }
        if !self.open {
            return;
        }
        let (index, mask, old) = match off {
            PR => (0, 7, self.pr),
            RLR => (1, MAX, self.rlr),
            WINR if self.profile.window => (2, MAX, self.win),
            _ => return,
        };
        if lanes & mask == 0 || self.pending[index] != 0 {
            return;
        }
        self.pending[index] = SYNC_EDGES;
        let next = crate::ip::merge(old, value, lanes, mask);
        match off {
            PR => {
                self.pr = next;
                self.div_phase %= self.divider()
            }
            RLR => self.rlr = next,
            _ => {
                self.win = next;
                self.count = self.rlr
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protection_and_window() {
        for profile in [F1, F4, G0, L4, H7] {
            let mut w = Iwdg::new(profile);
            w.clock(0, profile.hz);
            w.write(RLR, 2, !0);
            assert_eq!(w.read(RLR), MAX);
            w.write(KR, START, !0);
            w.write(KR, OPEN, !0);
            w.write(RLR, 2, !0);
            assert_eq!(w.read(SR), RVU);
            w.sync(5);
            assert_eq!(w.read(SR), 0);
            w.write(WINR, 1, !0);
            w.write(KR, FEED, !0);
            assert_eq!(w.expired, profile.window);
        }
    }
    proptest::proptest! {
    #[test]fn edges(pr in 0u32..8, reload in 0u32..50, ticks in 0u64..60000, split in 0u64..60000){
    let mut w=Iwdg::new(G0); w.clock(0,96000);
    for (reg,val) in [(KR,OPEN),(PR,pr),(RLR,reload)]{w.write(reg,val,!0)}
    w.sync(15);w.write(KR,START,!0);
    let mut count=reload;let mut expired=false;
    for edge in 1..=ticks/3{
    if edge%(4<<pr.min(6))==0 {if count==0{expired=true;break} count-=1;}
    }
    w.sync(15+ticks.min(split));
    let mut w:Iwdg=postcard::from_bytes(&postcard::to_allocvec(&w).unwrap()).unwrap();
    w.sync(15+ticks);assert_eq!(w.expired,expired);if !expired{assert_eq!(w.count,count);}
    }
    }
}
