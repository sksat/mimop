use super::*;
#[derive(Serialize, Deserialize)]
pub(super) struct Watchdog {
    pub signal: Signal,
    crv: u32,
    rren: u32,
    config: u32,
    requests: u32,
    remaining: Option<u64>,
    expired: bool,
}
impl Default for Watchdog {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            crv: !0,
            rren: 1,
            config: 1,
            requests: 0,
            remaining: None,
            expired: false,
        }
    }
}
impl Watchdog {
    pub fn valid(&self) -> bool {
        let paused = self.remaining.is_some();
        let running = self.signal.due.is_some();
        self.signal.valid(1)
            && self.config & !9 == 0
            && self.rren <= 255
            && self.requests & !self.rren == 0
            && (!self.expired || running)
            && (!paused || (!running && self.config & 1 == 0 && self.remaining != Some(0)))
            && if running || paused {
                self.crv >= 15 && self.requests != 0
            } else {
                self.requests == 0
            }
    }
    fn reload(&mut self, now: u64) {
        self.requests = self.rren;
        self.signal.due = Some(now.saturating_add(((u64::from(self.crv) + 1) * 15625).div_ceil(8)));
    }
    pub fn advance(&mut self, now: u64) -> bool {
        self.signal.due = None;
        if !self.expired {
            self.signal.raise(1);
            self.expired = true;
            if self.signal.events.irq() {
                self.signal.due = Some(now.saturating_add(3907));
                return false;
            }
        }
        true
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        let running = self.signal.due.is_some() || self.remaining.is_some();
        match o {
            0 if w == Some(1) && !running && self.rren != 0 && self.crv >= 15 => {
                self.reload(now);
                Some(0)
            }
            0x400 if w.is_none() => Some(running.into()),
            0x404 if w.is_none() => Some(self.requests),
            0x600..=0x61c if running && !self.expired && w == Some(0x6e524635) => {
                let bit = 1 << ((o - 0x600) / 4);
                if self.rren & bit == 0 {
                    return None;
                }
                self.requests &= !bit;
                if self.requests == 0 {
                    self.reload(now)
                }
                Some(0)
            }
            _ if running && w.is_some() => None,
            0x504 => register(&mut self.crv, w, !0),
            0x508 => register(&mut self.rren, w, 255),
            0x50c if w.is_none_or(|v| v & !9 == 0) => register(&mut self.config, w, 9),
            _ => None,
        }
    }
}
impl Bus {
    pub fn watchdog_sleep(&mut self, sleep: bool) {
        self.watchdog_pause(sleep, 1)
    }
    pub fn watchdog_halt(&mut self, halted: bool) {
        self.watchdog_pause(halted, 8)
    }
    fn watchdog_pause(&mut self, pause: bool, run_bit: u32) {
        let dog = &mut self.wdt;
        if dog.config & run_bit != 0 || dog.expired {
            return;
        }
        if pause {
            if let Some(d) = dog.signal.due.take() {
                dog.remaining = Some(d - self.now);
                self.schedule()
            }
        } else if let Some(t) = dog.remaining.take() {
            dog.signal.due = Some(self.now.saturating_add(t));
            self.schedule()
        }
    }
    pub fn dog_reset(&mut self) {
        self.reset();
        self.resetreas |= 2;
    }
}
