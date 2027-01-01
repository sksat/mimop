//! RM0433 §37.3.13. The burst controller alternates idle and run intervals.
//! Its counter only needs a deadline at the end of each interval.
use super::*;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Burst {
    control: u32,
    pub triggers: u32,
    compare: u32,
    period: u32,
    active_compare: u32,
    active_period: u32,
    inhibit: bool,
    count: u32,
    pub phase: u64,
    pub running: bool,
    pub idle: bool,
    pub waiting: u32,
    pending: u32,
}

impl Burst {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x3a0 => self.control | u32::from(self.running) << 31,
            0x3a4 => self.triggers,
            0x3a8 => self.compare,
            _ => self.period,
        }
    }
    fn source(&self) -> usize {
        ((self.control >> 2) & 15) as usize
    }
    fn divider(&self, clock: u64) -> u64 {
        clock << ((self.control >> 6) & 15)
    }
    pub fn held(&self, i: usize) -> bool {
        self.idle && self.control & (65536 << i) != 0
    }
    pub fn deadline(&self, clock: u64) -> Option<u64> {
        if !self.running || self.source() != 10 || clock == 0 {
            return None;
        }
        let end = if self.idle {
            self.active_compare
        } else {
            self.active_period
        };
        Some(u64::from(end + 1 - self.count) * self.divider(clock) - self.phase)
    }
    fn update(&mut self) {
        if !self.inhibit {
            self.active_compare = self.compare;
            self.active_period = self.period;
        }
    }
    pub fn advance_clock(&mut self, dt: u64, clock: u64) {
        if self.running && self.source() == 10 && clock != 0 {
            let divisor = self.divider(clock);
            self.phase += dt;
            self.count += (self.phase / divisor) as u32;
            self.phase %= divisor;
        }
    }
}

impl Hrtim {
    fn enter_idle(&mut self) {
        self.bm.idle = true;
        for (i, u) in self.units.iter_mut().enumerate() {
            if self.bm.held(i) {
                u.phase = 0;
                u.regs[4] = 0;
                u.repetition = u.regs[6];
            }
            if i != 0 {
                for ch in 0..2 {
                    if u.regs[25] & (4 << (16 * ch)) != 0 {
                        self.bm.waiting |= 1 << (2 * (i - 1) + ch);
                    }
                }
            }
        }
    }
    fn trigger_burst(&mut self) {
        if self.bm.control & 1 != 0 && !self.bm.running {
            self.bm.running = true;
            self.bm.phase = 0;
            self.bm.count = 0;
            self.enter_idle();
        }
    }
    pub(super) fn burst_events(&mut self, events: [u32; 6], local: [u32; 5]) {
        let b = &mut self.bm;
        let external = (local[0] >> 8 & 1) | (local[3] >> 8 & 2);
        let periods = (events[1] >> 13 & 1) | (events[4] >> 12 & 2);
        let combined = b.pending & periods;
        b.pending = b.pending & !periods | external;
        if b.control & 1 == 0 {
            return;
        }
        if b.running {
            if b.source() < 6 && events[b.source()] & 8192 != 0 {
                b.count += 1;
            }
            if b.count > b.active_compare {
                b.idle = false;
            }
            if b.count > b.active_period {
                self.isr |= 1 << 17;
                b.count = 0;
                b.update();
                b.running = b.control & 2 != 0;
                if b.running {
                    self.enter_idle();
                }
            }
            return;
        }
        let mut signals = combined << 27 | external << 29;
        for (i, e) in events.into_iter().enumerate() {
            let group = (e >> 13 & 1) | (e >> 3 & 2) | ((e & if i == 0 { 15 } else { 3 }) << 2);
            signals |= group << if i == 0 { 1 } else { 3 + 4 * i };
        }
        if signals & b.triggers != 0 {
            self.trigger_burst();
        }
    }
    pub(super) fn write_burst_mode(&mut self, off: u32, v: u32) -> Result<(), &'static str> {
        let b = &mut self.bm;
        match off {
            0x3a0 => {
                let control = v & 0x3f07ff;
                if b.control & 1 != 0 && control & 1 != 0 && control != b.control {
                    return Err("HRTIM live burst configuration");
                }
                if control & 1 == 0 || v >> 31 == 0 {
                    b.running = false;
                    b.idle = false;
                }
                if control & 1 != 0 && b.control & 1 == 0 {
                    if matches!(control >> 2 & 15, 6..=9 | 11..=15) {
                        return Err("HRTIM external or reserved burst clock");
                    }
                    if b.period == 0
                        || b.compare >= b.period
                        || (control & 0x3fc == 40 && b.compare == 0)
                    {
                        return Err("HRTIM burst timing");
                    }
                    if self.units[1..]
                        .iter()
                        .any(|u| u.regs[25] & 256 != 0 && u.regs[25] & 0x40004 != 0)
                    {
                        return Err("HRTIM burst with complementary dead time");
                    }
                    b.inhibit = false;
                    b.update();
                }
                b.control = control;
            }
            0x3a4 => {
                if v >> 31 != 0 {
                    return Err("HRTIM TIM7 burst trigger");
                }
                b.triggers = v & !1;
                if v & 1 != 0 {
                    self.trigger_burst();
                }
            }
            _ => {
                if b.running && b.control & 1024 == 0 {
                    return Err("HRTIM live burst timing without preload");
                }
                let value = v & 65535;
                if off == 0x3ac {
                    b.period = value;
                    b.inhibit = b.control & 1024 != 0;
                } else {
                    b.compare = value;
                    b.inhibit = false;
                }
                if b.control & 1 != 0
                    && !b.inhibit
                    && (b.compare >= b.period || b.control & 0x3fc == 40 && b.compare == 0)
                {
                    b.inhibit = true;
                    return Err("HRTIM burst timing");
                }
                if b.control & 1024 == 0 {
                    b.update();
                }
            }
        }
        Ok(())
    }
}
