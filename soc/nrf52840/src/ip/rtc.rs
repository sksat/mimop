use super::*;
const TRIGOVRFLW: u32 = 12;
const TICK: u32 = 1;
const OVERFLOW: u32 = 2;
const EVTEN: u32 = 0x340;
const EVTENSET: u32 = 0x344;
const EVTENCLR: u32 = 0x348;
const COUNTER: u32 = 0x504;
const PRESCALER: u32 = 0x508;
const MASK: u32 = 0xff_ffff;
#[derive(Default, Serialize, Deserialize)]
pub struct Rtc {
    running: bool,
    phase: Phase,
    counter: u32,
    prescaler: u32,
    cc: [u32; 4],
    pub events: Events,
    pub evten: u32,
}
impl Rtc {
    fn period(&self) -> u64 {
        15625 * (1 + u64::from(self.prescaler))
    }
    pub fn deadline(&self) -> Option<u64> {
        if !self.running {
            return None;
        }
        let mut steps = distance(self.counter, 0, MASK);
        for &cc in &self.cc {
            steps = steps.min(distance(self.counter, cc, MASK))
        }
        if (self.events.enabled | self.evten) & TICK != 0 {
            steps = 1
        }
        Some(self.phase.until(steps, self.period()))
    }
    pub fn advance(&mut self, ticks: u64, instance: usize) -> u32 {
        if !self.running {
            return 0;
        }
        let steps = self.phase.advance(ticks, self.period());
        if steps == 0 {
            return 0;
        }
        self.counter = self.counter.wrapping_add(steps as u32) & MASK;
        let mut flags = TICK;
        if self.counter == 0 {
            flags |= OVERFLOW
        }
        for (i, &value) in self.cc[..Self::channels(instance)].iter().enumerate() {
            if value == self.counter {
                flags |= 1 << (16 + i)
            }
        }
        self.events.flags |= flags;
        flags & self.evten
    }
    fn channels(instance: usize) -> usize {
        if instance == 0 { 3 } else { 4 }
    }
    pub fn access(&mut self, o: u32, w: Option<u32>, instance: usize) -> Option<u32> {
        let channels = Self::channels(instance);
        let mask = 3 | (((1 << channels) - 1) << 16);
        let w = if matches!(o, EVTEN | EVTENSET | EVTENCLR | INTENSET | INTENCLR) {
            w.map(|v| v & mask)
        } else {
            w
        };
        let v = w.unwrap_or(0);
        match o {
            START | STOP | CLEAR | TRIGOVRFLW => {
                if v & 1 != 0 {
                    match o {
                        START => {
                            self.phase = Phase::default();
                            self.running = true;
                        }
                        STOP => self.running = false,
                        _ => {
                            self.counter = if o == CLEAR { 0 } else { MASK - 15 };
                            self.phase = Phase::default();
                        }
                    }
                }
                Some(0)
            }
            COUNTER if w.is_none() => Some(self.counter),
            PRESCALER => {
                if !self.running && w.is_some() {
                    self.prescaler = v & 4095;
                    self.phase = Phase::default()
                }
                Some(self.prescaler)
            }
            EVTEN | EVTENCLR | EVTENSET => {
                if w.is_some() {
                    match o {
                        EVTEN => self.evten = v,
                        EVTENSET => self.evten |= v,
                        _ => self.evten &= !v,
                    }
                }
                Some(self.evten)
            }
            _ if let Some(i) = index(o, CC, channels) => {
                if w.is_some() {
                    self.cc[i] = v & MASK
                }
                Some(self.cc[i])
            }
            _ => self.events.access(
                o,
                index(o, 0x100, 2)
                    .or_else(|| index(o, EVENTS_COMPARE, channels).map(|i| i + 16))
                    .map(|i| i as u32),
                w,
            ),
        }
    }
}
impl Rtc {
    pub fn valid(&self) -> bool {
        self.prescaler <= 4095
            && self.phase.0 < self.period()
            && self.counter <= MASK
            && self.cc.iter().all(|&v| v <= MASK)
    }
}
