use super::*;
const COUNT: u32 = 8;
const TIMER_CLEAR: u32 = 12;
const SHUTDOWN: u32 = 16;
const CAPTURE: u32 = 0x40;
const MODE: u32 = 0x504;
const BITMODE: u32 = 0x508;
const PRESCALER: u32 = 0x510;
const STOP_SHIFT: u32 = 8;
#[derive(Serialize, Deserialize)]
pub struct Timer {
    pub(crate) running: bool,
    mode: u32,
    bits: u32,
    prescaler: u32,
    counter: u32,
    phase: Phase,
    cc: [u32; 6],
    shorts: u32,
    pub events: Events,
}
impl Default for Timer {
    fn default() -> Self {
        Self {
            running: false,
            mode: 0,
            bits: 0,
            prescaler: 4,
            counter: 0,
            phase: Phase::default(),
            cc: [0; 6],
            shorts: 0,
            events: Events::default(),
        }
    }
}
impl Timer {
    fn mask(&self) -> u32 {
        match self.bits {
            0 => 0xffff,
            1 => 0xff,
            2 => 0xff_ffff,
            _ => u32::MAX,
        }
    }
    fn period(&self) -> u64 {
        32 << self.prescaler
    }
    pub fn deadline(&self, channels: usize) -> Option<u64> {
        if !self.running || self.mode != 0 {
            return None;
        }
        self.cc[..channels]
            .iter()
            .map(|&v| {
                self.phase
                    .until(distance(self.counter, v, self.mask()), self.period())
            })
            .min()
    }
    pub fn advance(&mut self, ticks: u64, channels: usize) -> u32 {
        if !self.running || self.mode != 0 {
            return 0;
        }
        let n = self.phase.advance(ticks, self.period());
        self.increment(n, channels)
    }
    fn increment(&mut self, n: u64, channels: usize) -> u32 {
        if n == 0 {
            return 0;
        }
        self.counter = self.counter.wrapping_add(n as u32) & self.mask();
        let mut matches = 0;
        for (i, &v) in self.cc[..channels].iter().enumerate() {
            if self.counter == v & self.mask() {
                matches |= 1 << i
            }
        }
        self.events.flags |= matches << 16;
        matches
    }
    pub fn shortcuts(&mut self, matches: u32) {
        if self.shorts & matches != 0 {
            self.counter = 0
        }
        if self.shorts & (matches << STOP_SHIFT) != 0 {
            self.running = false
        }
    }
    pub fn is_task(o: u32, channels: usize) -> bool {
        matches!(o, START | STOP | COUNT | TIMER_CLEAR | SHUTDOWN)
            || index(o, CAPTURE, channels).is_some()
    }
    pub fn task(&mut self, o: u32, channels: usize) -> u32 {
        match o {
            START => self.running = true,
            STOP | SHUTDOWN => self.running = false,
            COUNT if self.running && self.mode != 0 => return self.increment(1, channels),
            TIMER_CLEAR => {
                self.counter = 0;
                self.phase = Phase::default()
            }
            _ => {
                if let Some(i) = index(o, CAPTURE, channels) {
                    self.cc[i] = self.counter
                }
            }
        }
        0
    }
    pub fn access(&mut self, o: u32, w: Option<u32>, channels: usize) -> Option<u32> {
        let reg = match o {
            MODE => &mut self.mode,
            BITMODE => &mut self.bits,
            PRESCALER => {
                if w.is_some() {
                    self.phase = Phase::default()
                }
                &mut self.prescaler
            }
            SHORTS => &mut self.shorts,
            _ if let Some(i) = index(o, CC, channels) => &mut self.cc[i],
            _ => {
                return self.events.access(
                    o,
                    index(o, EVENTS_COMPARE, channels).map(|i| 16 + i as u32),
                    w,
                );
            }
        };
        if let Some(v) = w {
            *reg = match o {
                PRESCALER => v & 15,
                MODE | BITMODE => v & 3,
                _ => v,
            }
        }
        Some(*reg)
    }
}
impl Timer {
    pub fn valid(&self) -> bool {
        self.prescaler <= 15 && self.phase.0 < self.period() && self.bits <= 3 && self.mode <= 3
    }
}
