//! RM0433 Figures 676–677. Count transitions during acquisition, then decode pulse widths.
use super::*;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Recovery {
    ratio: (u64, u64),
    last: Tick,
    phase: u64,
    level: Option<bool>,
    activity: u8,
    measured: u8,
    shortest: u16,
    longest: u16,
    search: u8,
    widths: [u16; 4],
    low: u16,
    high: u16,
    position: u8,
    elapsed: u32,
    width24: u32,
    width5: u32,
    pending: u32,
}
impl Recovery {
    pub(super) fn valid(&self) -> bool {
        self.measured <= 70
            && self.activity <= 4
            && self.position <= 127
            && self.search <= 70
            && self.phase < self.ratio.0.max(1)
            && self.widths.iter().all(|&w| w < 8192)
            && self.longest < 8192
            && self.shortest < 8192
            && self.elapsed <= 128 * 8192
    }
    fn code(&self, w: u16) -> u8 {
        if w < self.low.saturating_sub(1) {
            1
        } else if w >= self.low && w < self.high {
            2
        } else if w > self.high {
            3
        } else {
            0
        }
    }
    fn retry(&mut self, r: &mut Receiver) {
        r.framing_error();
        self.measured = 0;
        self.position = 0;
        self.search = 0;
        self.widths = [0; 4];
    }
    fn pulse(&mut self, r: &mut Receiver, w: u16) {
        if self.measured < 70 {
            if self.measured == 0 {
                self.shortest = w;
                self.longest = w;
            }
            self.shortest = self.shortest.min(w);
            self.longest = self.longest.max(w);
            self.measured += 1;
            if self.measured == 70 {
                self.low = self.longest / 2;
                self.high = self.low + self.shortest;
            }
            return;
        }
        let offset = self.position % 64;
        if offset < 8 {
            self.widths.rotate_left(1);
            self.widths[3] = w;
            self.search += 1;
            // Acquisition scans for any preamble. Once locked, a prefix
            // that cannot form B, M or W is already a framing violation.
            let codes = self.widths.map(|x| self.code(x));
            let count = usize::from(self.search.min(4));
            let patterns = [[3, 1, 1, 3], [3, 3, 1, 1], [3, 2, 1, 2]];
            let Some(index) = patterns
                .iter()
                .position(|p| p[..count] == codes[4 - count..])
            else {
                if r.locked || self.search >= 70 || self.position != 0 && count == 4 {
                    self.retry(r);
                }
                return;
            };
            if count < 4 {
                return;
            }
            let pre = index as u8 + 1;
            if self.position == 0 {
                self.elapsed = 0;
            }
            self.elapsed += self.widths.iter().copied().map(u32::from).sum::<u32>();
            self.position += 8;
            self.search = 0;
            r.begin(pre);
            return;
        }
        let size = self.code(w);
        if !matches!(size, 1 | 2) || offset % 2 == 1 && size != 1 {
            self.retry(r);
            return;
        }
        if size == 1 && offset % 2 == 1 {
            r.bits |= 1 << ((offset - 8) / 2);
        }
        self.position += size;
        self.elapsed += u32::from(w);
        match self.position {
            10 => self.pending = self.elapsed,
            48 => self.width24 = self.elapsed,
            80 => {
                self.low = (self.width24 / 32) as u16;
                self.high = (self.elapsed / 32) as u16;
                self.width5 = self.pending;
                if !r.locked {
                    r.locked = true;
                    r.flags |= 32;
                }
            }
            _ => {}
        }
        if self.position.is_multiple_of(64) {
            self.position %= 128;
            if r.locked {
                r.accept();
            }
        }
    }
}
impl Receiver {
    pub(super) fn width5(&self) -> u32 {
        self.recovery
            .as_ref()
            .filter(|c| c.width5 != 0)
            .map_or(10 * self.ui, |c| c.width5)
    }
    pub(super) fn thresholds(&self) -> u32 {
        let (lo, hi) = self
            .recovery
            .as_ref()
            .filter(|c| c.measured == 70)
            .map_or((3 * self.ui / 2, 5 * self.ui / 2), |c| {
                (u32::from(c.low), u32::from(c.high))
            });
        ((lo & 8191) << 16) | (hi & 8191)
    }
    /// CPU ticks per kernel clock. A stopped kernel has no timeout deadline.
    pub fn kernel(&mut self, now: Tick, ratio: (u64, u64)) {
        if self.cr & 3 == 0 {
            self.recovery = None;
            return;
        }
        let c = self.recovery.get_or_insert_with(Default::default);
        if c.ratio != ratio {
            c.ratio = ratio;
            c.last = now;
            c.phase = 0;
        }
    }
    pub fn next_event(&self) -> Option<Tick> {
        let c = self.recovery.as_ref()?;
        let (n, d) = c.ratio;
        if n == 0
            || d == 0
            || self.flags & 0x1c0 != 0
            || self.cr & 3 == 0
            || self.cr & 0x4000 != 0 && c.activity < 4
        {
            return None;
        }
        let ticks = (8192 * u128::from(n) - u128::from(c.phase)).div_ceil(u128::from(d));
        c.last.0.checked_add(u64::try_from(ticks).ok()?).map(Tick)
    }
    pub fn sync(&mut self, now: Tick) {
        if self.next_event().is_some_and(|t| t <= now) {
            self.flags |= 256;
        }
    }
    pub fn transition(&mut self, input: u8, level: bool, now: Tick) {
        if self.cr & 3 == 0 || self.cr >> 16 != u32::from(input) {
            return;
        }
        self.sync(now);
        if self.flags & 0x1c0 != 0 {
            return;
        }
        let Some(mut c) = self.recovery.take() else {
            return;
        };
        let (n, d) = c.ratio;
        if n != 0 && d != 0 && c.level != Some(level) && now >= c.last {
            let elapsed = u128::from(now.0 - c.last.0) * u128::from(d) + u128::from(c.phase);
            let cycles = elapsed / u128::from(n);
            c.phase = (elapsed % u128::from(n)) as u64;
            c.last = now;
            let first = c.level.replace(level).is_none();
            if self.cr & 0x4000 != 0 && c.activity < 4 {
                c.activity += 1;
            } else if !first {
                c.pulse(self, cycles as u16);
            }
        }
        self.recovery = Some(c);
    }
}
