//! Low-power timer (RM0444 §§26.4, 26.7). All elapsed time is measured in CPU ticks.
use super::merge;
use mimop::time::Tick;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Timer {
    isr: u32,
    ier: u32,
    cfgr: u32,
    cr: u32,
    counter: u32,
    programmed: [u32; 2],
    active: [u32; 2],
    pending: u32,
    reset: u8,
    running: bool,
    once: bool,
    routed: bool,
    down: bool,
    skip: u8,
    set: bool,
    pins: [bool; 3],
    phase: u64,
    prescale: u64,
    anchor: u64,
    cpu: u32,
    rate: u32,
    gate: bool,
}

/// Allocate low-power counters only when firmware accesses their registers.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Lptim(Option<Box<[Timer; 5]>>);

impl Lptim {
    /// Whether clock changes have to be propagated.
    pub fn configured(&self) -> bool {
        self.0.is_some()
    }
    /// Synchronize before changing the kernel source or entering Stop.
    pub fn clock(&mut self, i: usize, now: Tick, cpu: u32, rate: u32, gate: bool, reset: bool) {
        let t = &mut self.0.get_or_insert_with(Default::default)[i];
        t.sync(now);
        if reset {
            *t = Timer {
                anchor: now.0,
                ..Default::default()
            };
        }
        if cpu != t.cpu || rate != t.rate {
            t.phase = 0;
        }
        t.cpu = cpu;
        t.rate = rate;
        t.gate = gate;
    }
    /// Earliest unasserted interrupt or output transition.
    pub fn deadline(&self) -> Option<Tick> {
        self.0.as_ref()?.iter().filter_map(Timer::deadline).min()
    }
    /// Interrupt line after IER masking.
    pub fn irq(&self, i: usize) -> bool {
        self.0.as_ref().is_some_and(|a| a[i].ier & a[i].isr != 0)
    }
    /// Current register value with lazy counter synchronization.
    pub fn read(&self, i: usize, off: u32, now: Tick) -> u32 {
        let Some(t) = self.0.as_ref().map(|a| &a[i]).filter(|t| t.gate) else {
            return 0;
        };
        let mut t = t.clone();
        t.sync(now);
        match off {
            0 => t.isr,
            8 => t.ier,
            12 => t.cfgr,
            16 => t.cr,
            20 => t.programmed[0],
            24 => t.programmed[1],
            28 => t.counter,
            _ => 0,
        }
    }
    /// Apply an APB write to an enabled instance.
    pub fn write(
        &mut self,
        i: usize,
        off: u32,
        v: u32,
        lanes: u32,
        now: Tick,
    ) -> Result<(), &'static str> {
        let t = &mut self.0.get_or_insert_with(Default::default)[i];
        t.sync(now);
        if !t.gate {
            return Ok(());
        }
        match off {
            4 => t.isr &= !(v & lanes & 127),
            8 => t.ier = merge(t.ier, v, lanes, 127),
            12 if t.cr & 1 == 0 => {
                t.cfgr = merge(t.cfgr, v, lanes, 0x01fe_eedf);
                if t.cfgr & 0xd8 != 0 {
                    return Err("unsupported: LPTIM input filter");
                }
                if t.cfgr & (3 << 17) != 0 && t.cfgr & (7 << 13) != 0 {
                    return Err("unsupported: LPTIM internal trigger");
                }
            }
            16 => {
                let n = merge(t.cr, v, lanes, 31);
                if n & 16 != 0 {
                    return Err("unsupported: LPTIM asynchronous reset on read");
                }
                if n & 1 != 0 && t.cr & 1 == 0 && t.cfgr & 1 != 0 {
                    t.skip = 5;
                }
                t.cr = n & 9;
                if n & 1 == 0 {
                    t.running = false;
                    t.counter = 0;
                    t.phase = 0;
                    t.prescale = 0;
                    t.set = false;
                    t.pending = 0;
                    t.reset = 0;
                } else {
                    if n & 8 != 0 {
                        t.reset = 3;
                    }
                    if n & 6 != 0 {
                        t.once = n & 2 != 0;
                        t.running = t.cfgr & (3 << 17) == 0;
                        t.counter = 0;
                        t.prescale = 0;
                        t.set = false;
                    }
                }
            }
            20 | 24 if t.cr & 1 != 0 => {
                let j = ((off - 20) / 4) as usize;
                if t.pending & (8 << j) != 0 {
                    return Err("unsupported: LPTIM write before synchronization");
                }
                t.programmed[j] = merge(t.programmed[j], v, lanes, 65535);
                t.pending |= 8 << j;
            }
            32 if v & lanes != 0 => return Err("unsupported: LPTIM input remap"),
            _ => {}
        }
        Ok(())
    }
    /// Schedule waveform edges only for observed outputs.
    pub fn route(&mut self, i: usize, routed: bool) {
        if let Some(a) = self.0.as_mut() {
            a[i].routed = routed;
        }
    }
    /// Level of the alternate function output.
    pub fn output(&self, i: usize) -> Option<bool> {
        let t = &self.0.as_ref()?[i];
        (t.cr & 1 != 0).then_some(t.set ^ (t.cfgr & (1 << 21) != 0))
    }
    /// Sample IN1, IN2 or ETR, indexed from zero.
    pub fn input(&mut self, i: usize, pin: usize, high: bool, now: Tick) {
        let Some(t) = self.0.as_mut().map(|a| &mut a[i]) else {
            return;
        };
        t.sync(now);
        if std::mem::replace(&mut t.pins[pin], high) == high || t.cr & 1 == 0 {
            return;
        }
        let edge = if high { 1 } else { 2 };
        let polarity = t.cfgr >> 1 & 3;
        if pin == 0 && t.cfgr & 1 != 0 && (polarity == 0) == high && t.skip > 0 {
            t.skip -= 1;
            return;
        }
        if pin == 2 {
            if (t.cfgr >> 17) & edge != 0 && (!t.running || t.cfgr & (1 << 19) != 0) {
                t.running = true;
                t.isr |= 4;
                t.counter = 0;
                t.prescale = 0;
            }
        } else if t.running {
            if t.cfgr & (1 << 24) != 0 {
                if polarity == 2 || (polarity == 0 && high) || (polarity == 1 && !high) {
                    let down = (t.pins[0] == t.pins[1]) ^ (pin == 1);
                    if down != t.down {
                        t.isr |= if down { 64 } else { 32 };
                        t.down = down;
                    }
                    if down {
                        if t.counter == 0 {
                            t.counter = t.active[1];
                            t.isr |= 2;
                        } else {
                            t.counter -= 1;
                        }
                    } else {
                        t.advance(1);
                    }
                }
            } else if pin == 0 && t.external() && (polarity == 2 || (polarity == 0) == high) {
                t.count(1);
            }
        }
    }
}

impl Timer {
    fn external(&self) -> bool {
        self.cfgr & (1 | 1 << 23 | 1 << 24) != 0
    }
    fn divisor(&self) -> u64 {
        1 << (self.cfgr >> 9 & 7)
    }
    fn sync(&mut self, now: Tick) {
        if now.0 <= self.anchor {
            return;
        }
        let dt = now.0 - self.anchor;
        self.anchor = now.0;
        if self.cr & 1 == 0 || self.rate == 0 || self.cpu == 0 {
            return;
        }
        let total = u128::from(dt) * u128::from(self.rate) + u128::from(self.phase);
        self.phase = (total % u128::from(self.cpu)) as u64;
        let mut clocks = (total / u128::from(self.cpu)) as u64;
        if clocks == 0 {
            return;
        }
        if self.pending != 0 {
            self.isr |= self.pending;
            self.pending = 0;
            if self.cfgr & (1 << 22) == 0 || !self.running || self.active[1] == 0 {
                self.active = self.programmed;
            }
        }
        if self.reset != 0 {
            let n = clocks.min(u64::from(self.reset));
            self.reset -= n as u8;
            if self.reset == 0 {
                self.counter = 0;
                self.cr &= !8;
                clocks -= n;
            }
        }
        if self.running && !self.external() {
            self.count(clocks);
        }
    }
    fn count(&mut self, n: u64) {
        let total = self.prescale + n;
        self.prescale = total % self.divisor();
        self.advance(total / self.divisor());
    }
    fn advance(&mut self, mut n: u64) {
        while n > 0 && self.running {
            let [cmp, arr] = self.active.map(u64::from);
            let start = u64::from(self.counter);
            let period = arr + 1;
            let wrap = period.saturating_sub(start).max(1);
            let take = if self.once || self.programmed != self.active {
                n.min(wrap)
            } else {
                n
            };
            let end = start + take;
            if cmp <= arr && end >= if start < cmp { cmp } else { period + cmp } {
                self.isr |= 1;
            }
            if end >= if start < arr { arr } else { period + arr } {
                self.isr |= 2;
            }
            self.counter = (end % period) as u32;
            if self.cfgr & (1 << 20) != 0 {
                self.set |= cmp < arr && end > cmp;
            } else {
                self.set = u64::from(self.counter) > cmp && u64::from(self.counter) < arr;
            }
            n -= take;
            if take >= wrap {
                self.active = self.programmed;
                if self.once {
                    self.running = false;
                }
            }
        }
    }
    fn deadline(&self) -> Option<Tick> {
        if self.cr & 1 == 0 || self.rate == 0 || self.cpu == 0 {
            return None;
        }
        let mut clocks = if self.pending != 0 {
            1
        } else if self.reset != 0 {
            u64::from(self.reset)
        } else {
            u64::MAX
        };
        if self.running && !self.external() {
            let [cmp, arr] = self.active.map(u64::from);
            let cnt = u64::from(self.counter);
            let period = arr + 1;
            let wrap = period.saturating_sub(cnt).max(1);
            let mut steps = if self.once || self.active != self.programmed {
                wrap
            } else {
                u64::MAX
            };
            for (flag, value) in [(1, cmp), (2, arr)] {
                if value <= arr && self.ier & !self.isr & flag != 0 {
                    steps = steps.min(if value > cnt {
                        value - cnt
                    } else {
                        wrap + value
                    });
                }
            }
            if self.routed && cmp + 1 < arr {
                if self.set && self.cfgr & (1 << 20) == 0 && cnt < arr {
                    steps = steps.min(arr - cnt);
                }
                if !self.set {
                    steps = steps.min(if cnt <= cmp {
                        cmp + 1 - cnt
                    } else {
                        wrap + cmp + 1
                    });
                }
            }
            if steps != u64::MAX {
                clocks = clocks.min(steps * self.divisor() - self.prescale);
            }
        }
        if clocks == u64::MAX {
            return None;
        }
        let dt = (u128::from(clocks) * u128::from(self.cpu) - u128::from(self.phase))
            .div_ceil(u128::from(self.rate));
        self.anchor.checked_add(u64::try_from(dt).ok()?).map(Tick)
    }
}
