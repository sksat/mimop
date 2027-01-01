use super::*;
pub(super) const COMP: u32 = 0x40013000;
#[derive(Serialize, Deserialize)]
pub(super) struct Comparator {
    pub signal: Signal,
    pub enable: u32,
    pin: u32,
    reference: u32,
    external: u32,
    detect: u32,
    threshold: u32,
    mode: u32,
    hyst: u32,
    shorts: u32,
    ready: bool,
    above: bool,
    result: bool,
}
impl Default for Comparator {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            enable: 0,
            pin: 0,
            reference: 4,
            external: 0,
            detect: 0,
            threshold: 0,
            mode: 0,
            hyst: 0,
            shorts: 0,
            ready: false,
            above: false,
            result: false,
        }
    }
}
impl Comparator {
    pub fn valid(&self) -> bool {
        self.signal.valid(15)
            && self.pin < 8
            && self.external < 8
            && self.reference < 16
            && self.enable <= 2
            && self.detect <= 2
            && self.threshold & !0x3f3f == 0
            && self.hyst <= 1
            && self.shorts <= 31
            && matches!(self.mode,0..=2|256..=258)
    }
    pub fn pins(&self) -> u32 {
        if self.enable == 0 {
            return 0;
        }
        let ext = if self.enable == 1 {
            self.reference == 7
        } else {
            self.mode & 256 != 0 || self.reference == 5
        };
        (1 << self.pin) | if ext { 1 << self.external } else { 0 }
    }
    fn stop(&mut self) {
        self.signal.due = None;
        self.ready = false;
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0 if w == Some(1) && self.enable != 0 => {
                let us = if self.enable == 1 {
                    140
                } else if self.mode & 256 == 0 && self.reference < 3 {
                    50
                } else {
                    3
                };
                self.ready = false;
                self.signal.due = Some(now.saturating_add(us * 64));
                Some(0)
            }
            4 if w == Some(1) => {
                self.stop();
                Some(0)
            }
            8 if w == Some(1) && self.ready => {
                self.result = self.above;
                Some(0)
            }
            0x200 => register(&mut self.shorts, w, 31),
            0x400 if w.is_none() => Some(self.result.into()),
            0x500 => {
                if let Some(v) = w {
                    if v > 2
                        || v == 1 && self.reference == 7 && self.external > 1
                        || v == 2
                            && self.mode & 256 == 0
                            && (!matches!(self.reference, 0..=2 | 4 | 5)
                                || self.threshold & 63 > self.threshold >> 8)
                    {
                        return None;
                    }
                    if v != self.enable {
                        self.stop();
                        self.enable = v
                    }
                }
                Some(self.enable)
            }
            _ if w.is_some() && self.enable != 0 => None,
            0x504 => register(&mut self.pin, w, 7),
            0x508 => register(&mut self.reference, w, 15),
            0x50c => register(&mut self.external, w, 7),
            0x520 => register(&mut self.detect, w, 2),
            0x530 if w.is_none_or(|v| v & !0x3f3f == 0) => register(&mut self.threshold, w, !0),
            0x534 if w.is_none_or(|v| matches!(v,0..=2|256..=258)) => {
                register(&mut self.mode, w, !0)
            }
            0x538 => register(&mut self.hyst, w, 1),
            _ => None,
        }
    }
    fn compare(&mut self, analog: &[Option<u32>; 8], initial: bool, vdd: i32) -> bool {
        // Use 1/64 mV to retain the ladder fractions and half-hysteresis thresholds.
        let vin = analog[self.pin as usize].unwrap_or(0) as i32 * 64;
        let ext = analog[self.external as usize].unwrap_or(0) as i32;
        let (threshold, band) = if self.enable == 1 {
            let reference = match self.reference {
                7 => ext * 64,
                r @ 0..=6 => vdd * (r as i32 + 1) * 8,
                r => vdd * (2 * r as i32 - 15) * 4,
            };
            (reference, 35 * 32)
        } else if self.mode & 256 != 0 {
            (ext * 64, 50 * 32)
        } else {
            let reference = match self.reference {
                0 => 1200,
                1 => 1800,
                2 => 2400,
                4 => vdd,
                _ => ext,
            };
            let tap = if self.above && !initial {
                self.threshold & 63
            } else {
                self.threshold >> 8
            };
            (reference * (1 + tap as i32), 0)
        };
        let limit = threshold
            + if initial || self.hyst == 0 {
                0
            } else if self.above {
                -band
            } else {
                band
            };
        let old = self.above;
        if vin != limit || initial {
            self.above = vin > limit
        }
        old != self.above
    }
    pub fn startup(&mut self, analog: &[Option<u32>; 8], vdd: i32) {
        self.signal.due = None;
        self.ready = true;
        self.compare(analog, true, vdd);
        self.signal.raise(1);
        if self.shorts & 1 != 0 {
            self.result = self.above
        }
        if self.shorts & 2 != 0 {
            self.stop()
        }
    }
}
impl Bus {
    pub fn analog_changed(&mut self) {
        let off = self.off_mode();
        let c = &mut self.comp;
        if !c.ready || !c.compare(&self.analog, false, self.supply.0.into()) {
            return;
        }
        if off {
            if c.enable == 1 && (c.detect == 0 || c.detect == if c.above { 1 } else { 2 }) {
                self.analog_wake
                    .get_or_insert(self.now.saturating_add(5 * 64));
            }
            return;
        }
        let flags = 8 | if c.above { 4 } else { 2 };
        c.signal.raise(flags);
        if c.shorts & (flags << 1) != 0 {
            c.stop()
        }
        self.finish_device(24, COMP);
        self.propagate();
    }
}
