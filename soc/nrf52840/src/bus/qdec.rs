use super::*;
pub(super) const QDEC: u32 = 0x40012000;
const REPORT: [u16; 9] = [10, 40, 80, 120, 160, 200, 240, 280, 1];
#[derive(Serialize, Deserialize)]
pub(super) struct Qdec {
    pub signal: Signal,
    pins: [u32; 3],
    enable: u32,
    polarity: u32,
    period: u32,
    report: u32,
    debounce: u32,
    pre: u32,
    shorts: u32,
    led: bool,
    previous: u8,
    filtered: u8,
    first: u8,
    changed: u8,
    elapsed: u32,
    samples: u16,
    sample: i32,
    acc: i32,
    snapshot: i32,
    double: u32,
    double_read: u32,
}
impl Default for Qdec {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            pins: [!0; 3],
            enable: 0,
            polarity: 0,
            period: 0,
            report: 0,
            debounce: 0,
            pre: 16,
            shorts: 0,
            led: false,
            previous: 0,
            filtered: 0,
            first: 0,
            changed: 0,
            elapsed: 0,
            samples: 0,
            sample: 0,
            acc: 0,
            snapshot: 0,
            double: 0,
            double_read: 0,
        }
    }
}
impl Qdec {
    pub fn pins(&self) -> u64 {
        if self.enable == 0 {
            return 0;
        }
        pin_functions::pin_mask(self.pins)
    }
    pub fn valid(&self) -> bool {
        self.signal.valid(31)
            && self.enable <= 1
            && self.polarity <= 1
            && self.debounce <= 1
            && self.period <= 10
            && self.report <= 8
            && self.shorts <= 127
            && (1..=511).contains(&self.pre)
            && self.previous < 4
            && self.filtered < 4
            && self.samples < 280
            && self.elapsed < self.us()
            && (-1024..=1023).contains(&self.acc)
            && self.double <= 15
            && self
                .signal
                .due
                .is_none_or(|_| self.enable == 1 && self.pins[1] < 48 && self.pins[2] < 48)
    }
    fn us(&self) -> u32 {
        128 << self.period
    }
    fn pair(&self, pads: u64) -> u8 {
        (((pads >> self.pins[1]) & 1) * 2 + ((pads >> self.pins[2]) & 1)) as u8
    }
    pub fn output(&self) -> (u64, u64) {
        if self.pins[0] >= 48 || self.enable == 0 {
            return (0, 0);
        }
        let mask = 1 << self.pins[0];
        (
            mask,
            if self.led == (self.polarity == 1) {
                mask
            } else {
                0
            },
        )
    }
    fn schedule(&mut self, now: u64) {
        self.led = self.debounce != 0 || self.pre >= self.us();
        let us = if self.debounce != 0 {
            1
        } else if self.pins[0] < 48 && !self.led {
            self.us() - self.pre
        } else {
            self.us()
        };
        self.signal.due = Some(now.saturating_add(64 * u64::from(us)));
    }
    fn stop(&mut self) {
        self.signal.due = None;
        self.led = false;
        self.signal.raise(16);
    }
    fn capture(&mut self, acc: bool, dbl: bool) {
        if acc {
            self.snapshot = std::mem::take(&mut self.acc)
        }
        if dbl {
            self.double_read = std::mem::take(&mut self.double)
        }
    }
    pub fn access(&mut self, now: u64, pads: u64, o: u32, w: Option<u32>) -> Option<u32> {
        let running = self.signal.due.is_some();
        match o {
            0..=16 if w == Some(1) && self.enable == 1 => {
                match o {
                    0 if !running
                        && self.pins[1] < 48
                        && self.pins[2] < 48
                        && self.pins[1] != self.pins[2] =>
                    {
                        self.previous = self.pair(pads);
                        self.filtered = self.previous;
                        self.samples = 0;
                        self.elapsed = 0;
                        self.schedule(now);
                    }
                    4 => self.stop(),
                    8 | 12 | 16 => self.capture(o != 16, o != 12),
                    _ => return None,
                }
                Some(0)
            }
            0x200 => register(&mut self.shorts, w, 127),
            0x50c if w.is_none() => Some(self.sample as u32),
            0x514 if w.is_none() => Some(self.acc as u32),
            0x518 if w.is_none() => Some(self.snapshot as u32),
            0x544 if w.is_none() => Some(self.double),
            0x548 if w.is_none() => Some(self.double_read),
            _ if running && w.is_some() => None,
            0x500 => register(&mut self.enable, w, 1),
            0x504 => register(&mut self.polarity, w, 1),
            0x508 => register(&mut self.period, w, 10),
            0x510 => register(&mut self.report, w, 8),
            0x51c..=0x524 if w.is_none_or(|v| v < 48 || v >> 31 != 0) => {
                register(&mut self.pins[((o - 0x51c) / 4) as usize], w, !0)
            }
            0x528 => register(&mut self.debounce, w, 1),
            0x540 if w != Some(0) => register(&mut self.pre, w, 511),
            _ => None,
        }
    }
    pub fn advance(&mut self, now: u64, pads: u64) {
        let mut pair = self.pair(pads);
        if self.debounce != 0 {
            if self.elapsed == 0 {
                self.first = pair;
                self.changed = 0;
            }
            self.changed |= pair ^ self.first;
            self.elapsed += 1;
            if self.elapsed < self.us() {
                self.signal.due = Some(now.saturating_add(64));
                return;
            }
            self.elapsed = 0;
            // Each phase must stay stable independently. Decode the preceding filter period.
            let stable = (self.filtered & self.changed) | (pair & !self.changed);
            pair = std::mem::replace(&mut self.filtered, stable);
        } else if self.pins[0] < 48 && !self.led {
            self.led = true;
            self.signal.due = Some(now.saturating_add(64 * u64::from(self.pre)));
            return;
        }
        self.sample = [[0, 1, -1, 2], [-1, 0, 2, 1], [1, 2, 0, -1], [2, -1, 1, 0]]
            [self.previous as usize][pair as usize];
        self.previous = pair;
        let mut events = 1;
        if self.sample == 2 {
            if self.double == 15 {
                events |= 4
            } else {
                self.double += 1
            }
        } else if (-1024..=1023).contains(&(self.acc + self.sample)) {
            self.acc += self.sample
        } else {
            events |= 4
        }
        self.samples += 1;
        if self.samples == REPORT[self.report as usize] {
            self.samples = 0;
            if self.acc != 0 {
                events |= 2
            }
            if self.double != 0 {
                events |= 8
            }
        }
        self.signal.raise(events);
        let report = events & 2 != 0;
        let dbl = events & 8 != 0;
        let both = self.shorts & 64 != 0 || report && self.shorts & 1 != 0;
        self.capture(
            both || report && self.shorts & 4 != 0,
            both || dbl && self.shorts & 16 != 0,
        );
        if self.shorts & 2 != 0 || report && self.shorts & 8 != 0 || dbl && self.shorts & 32 != 0 {
            self.stop()
        } else {
            self.schedule(now)
        }
    }
}
