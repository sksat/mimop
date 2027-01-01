use super::*;
pub(super) const PWM: [u32; 4] = [0x4001c000, 0x40021000, 0x40022000, 0x4002d000];
#[derive(Serialize, Deserialize)]
pub(super) struct Pwm {
    pub signal: Signal,
    enabled: u32,
    mode: u32,
    top: u32,
    div: u32,
    decoder: u32,
    loops: u32,
    shorts: u32,
    pin: [u32; 4],
    seq: [[u32; 4]; 2],
    active: [u32; 4],
    current: usize,
    offset: u32,
    remaining: u32,
    wait: u32,
    stop: bool,
    step: bool,
    playing: bool,
    duty: [u16; 4],
    start: u64,
    phase: u64,
    period: u64,
    high: u64,
    mask: u64,
}
impl Default for Pwm {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            enabled: 0,
            mode: 0,
            top: 1023,
            div: 0,
            decoder: 0,
            loops: 0,
            shorts: 0,
            pin: [1 << 31; 4],
            seq: [[0; 4]; 2],
            active: [0; 4],
            current: 0,
            offset: 0,
            remaining: 0,
            wait: 0,
            stop: false,
            step: false,
            playing: false,
            duty: [0; 4],
            start: 0,
            phase: 0,
            period: 0,
            high: 0,
            mask: 0,
        }
    }
}
impl Pwm {
    pub fn pins(&self) -> u64 {
        if self.enabled == 0 {
            return 0;
        }
        pin_functions::pin_mask(self.pin)
    }
    pub fn valid(&self, tick: u64) -> bool {
        self.current < 2
            && self.signal.valid(0xfe)
            && self.enabled <= 1
            && self.shorts <= 31
            && self.loops <= 65535
            && self.offset <= self.active[1]
            && (self.signal.due.is_some() || (self.mask == 0 && !self.playing))
            && self.active[1] <= 32767
            && self.active[2] <= 0xffffff
            && self.active[3] <= 0xffffff
            && self.start <= tick
            && self.mask >> 48 == 0
            && self.high & !self.mask == 0
            && self.signal.due.is_none_or(|d| {
                self.enabled == 1
                    && self.phase < self.period
                    && self.period <= (32767 << 10)
                    && d <= self.start.saturating_add(self.period - self.phase)
            })
            && self.div <= 7
            && self.mode <= 1
            && self.decoder <= 7
            && self.top <= 32767
            && self.offset <= 32767
            && self.pin.iter().all(|&p| p < 48 || p >> 31 != 0)
            && self
                .seq
                .iter()
                .all(|s| s[1] <= 32767 && s[2] <= 0xffffff && s[3] <= 0xffffff)
    }
    fn load(&mut self, ram: &Dma<'_>) -> Option<()> {
        if self.offset == 0 {
            self.active = self.seq[self.current];
        }
        let [ptr, count, refresh, delay] = self.active;
        let mode = (self.decoder & 3) as usize;
        let words = [1, 2, 4, 4][mode];
        if ptr & 1 != 0 || count < self.offset + words || !count.is_multiple_of(words) {
            return None;
        }
        let i = Bus::sram_offset(ptr, count * 2)? + 2 * self.offset as usize;
        for (ch, duty) in self.duty.iter_mut().enumerate() {
            let j = i + 2 * (ch * words as usize / 4);
            *duty = u16::from_le_bytes([ram.byte(j)?, ram.byte(j + 1)?]);
        }
        if mode == 3 {
            self.top = u32::from(self.duty[3] & 32767);
        }
        if self.offset == 0 {
            self.signal.raise(4 << self.current)
        }
        self.offset += words;
        self.wait = refresh;
        if self.offset == count {
            self.signal.raise(16 << self.current);
            self.wait += delay;
            self.stop |= self.shorts & (1 << self.current) != 0;
        }
        Some(())
    }
    fn begin(&mut self, n: usize, ram: &Dma<'_>) -> Option<()> {
        self.playing = true;
        self.stop = false;
        self.step = false;
        self.remaining = self.loops;
        self.current = n;
        self.offset = 0;
        self.load(ram)
    }
    fn live_clock(&mut self, now: u64, mode: u32, div: u32) -> Option<()> {
        if mode > 1 || div > 7 {
            return None;
        }
        if (mode, div) == (self.mode, self.div) {
            return Some(());
        }
        let elapsed = now - self.start + self.phase;
        let unit = 4 << self.div;
        let top = self.period >> self.mode;
        // The specification does not define the prescaler remainder or a reversal on the down slope.
        if (div != self.div && !elapsed.is_multiple_of(unit))
            || (mode != self.mode && elapsed >= top)
        {
            return None;
        }
        self.phase = (elapsed << div) >> self.div;
        self.period = ((top << div) >> self.div) << mode;
        self.mode = mode;
        self.div = div;
        self.start = now;
        self.edge(now)
    }
    fn begin_period(&mut self, now: u64) {
        self.phase = 0;
        self.start = now;
        self.period = u64::from(self.top) << (2 + self.div + self.mode);
    }
    fn edge(&mut self, now: u64) -> Option<()> {
        if self.top < 3 {
            return None;
        }
        let unit = 4u64 << self.div;
        let top = self.period >> self.mode;
        let elapsed = now - self.start + self.phase;
        let mut next = self.period;
        self.mask = 0;
        self.high = 0;
        for (ch, &pin) in self.pin.iter().enumerate() {
            if pin >= 48 || ch == 3 && self.decoder & 3 == 3 {
                continue;
            }
            let bit = 1u64 << pin;
            self.mask |= bit;
            let duty = self.duty[ch];
            let cmp = u64::from(duty & 32767) * unit;
            let mut before = cmp >= top || elapsed < cmp;
            if cmp > 0 && cmp < top {
                if elapsed < cmp {
                    next = next.min(cmp)
                }
                if self.mode == 1 {
                    let back = self.period - cmp;
                    if elapsed < back {
                        next = next.min(back)
                    } else {
                        before = true;
                    }
                }
            }
            if before == (duty & 32768 != 0) {
                self.high |= bit;
            }
        }
        self.signal.due = Some(self.start.saturating_add(next - self.phase));
        Some(())
    }
    fn halt(&mut self) {
        self.playing = false;
        self.mask = 0;
        self.high = 0;
        self.signal.due = None;
        self.stop = false;
    }
    pub fn advance(&mut self, now: u64, ram: &Dma<'_>) -> Option<()> {
        if now - self.start + self.phase >= self.period {
            self.signal.raise(64);
            if self.stop {
                self.halt();
                self.signal.raise(2);
                return Some(());
            }
            if self.playing && (self.decoder & 4 == 0 || self.step) {
                self.step = false;
                if self.wait != 0 && self.decoder & 4 == 0 {
                    self.wait -= 1;
                } else if self.offset < self.active[1] {
                    self.load(ram)?
                } else if self.remaining == 0 {
                    self.playing = false;
                } else {
                    if self.current == 1 {
                        self.remaining -= 1;
                    }
                    if self.remaining == 0 {
                        self.playing = false;
                        self.signal.raise(128);
                        match self.shorts & 28 {
                            4 => self.begin(0, ram)?,
                            8 => self.begin(1, ram)?,
                            16 => {
                                self.halt();
                                self.signal.raise(2);
                                return Some(());
                            }
                            0 => {}
                            _ => return None,
                        }
                    } else {
                        self.current ^= 1;
                        self.offset = 0;
                        self.load(ram)?
                    }
                }
            }
            self.begin_period(now);
        }
        self.edge(now)
    }
    pub fn access(&mut self, now: u64, ram: &Dma<'_>, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            4..=16 if w == Some(1) && self.enabled == 1 => {
                match o {
                    4 if self.signal.due.is_some() => self.stop = true,
                    4 => self.signal.raise(2),
                    8 | 12 => {
                        self.begin(((o - 8) / 4) as usize, ram)?;
                        self.begin_period(now);
                        self.edge(now)?
                    }
                    16 if self.decoder & 4 != 0 && self.playing => self.step = true,
                    _ => return None,
                }
                Some(0)
            }
            0x200 if w.is_none_or(|v| (v & 28).count_ones() <= 1) => {
                register(&mut self.shorts, w, 31)
            }
            0x500 => {
                if w == Some(0) {
                    self.halt()
                }
                register(&mut self.enabled, w, 1)
            }
            0x504 | 0x50c if self.signal.due.is_some() && w.is_some() => {
                let v = w?;
                if o == 0x504 {
                    self.live_clock(now, v, self.div)?
                } else {
                    self.live_clock(now, self.mode, v)?
                }
                Some(v)
            }
            0x504 => register(&mut self.mode, w, 1),
            0x508 if w.is_none_or(|v| v >= 3) => register(&mut self.top, w, 32767),
            0x50c => register(&mut self.div, w, 7),
            0x510 => register(&mut self.decoder, w, 7),
            0x514 => register(&mut self.loops, w, 65535),
            0x520..=0x52c | 0x540..=0x54c => {
                let j = ((o & 15) / 4) as usize;
                register(
                    &mut self.seq[usize::from(o >= 0x540)][j],
                    w,
                    [!0, 32767, 0xffffff, 0xffffff][j],
                )
            }
            0x560..=0x56c if w.is_none_or(|v| v < 48 || v >> 31 != 0) => {
                register(&mut self.pin[((o - 0x560) / 4) as usize], w, !0)
            }
            _ => None,
        }
    }
}
impl Bus {
    pub(super) fn pwm_levels(&self) -> (u64, u64) {
        let mut mask = 0;
        let mut high = 0;
        for p in self.pwm.iter() {
            mask |= p.mask;
            high |= p.high;
        }
        (mask, high)
    }
    pub(super) fn pwm_pads(&mut self) {
        self.pwm_output = self.pwm_levels();
        self.resolve()
    }
}
