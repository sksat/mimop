//! Clocked samples at the channel boundary (RM0351 §24, RM0433 §30).
use mimop::time::Tick;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Cic {
    integrators: [i64; 5],
    combs: [i64; 5],
    taps: [i64; 2],
    count: u32,
    sum: i64,
    added: u32,
    warm: bool,
}
impl Cic {
    fn input(&mut self, fcr: u32, mut x: i64) -> Option<i64> {
        let n = (fcr >> 29) as usize;
        let rate = 1 + (fcr >> 16 & 1023);
        let stages = if n == 0 { 2 } else { n };
        if rate != 1 {
            // Modular accumulation preserves the differences even after wraparound.
            for acc in &mut self.integrators[..stages] {
                *acc = acc.wrapping_add(x);
                x = *acc;
            }
            self.count += 1;
            let delay = if n == 0 { 2 } else { n as u32 };
            let phase = if self.warm { 0 } else { delay };
            if self.count < phase || !(self.count - phase).is_multiple_of(rate) {
                return None;
            }
            for acc in &mut self.combs[..stages] {
                x = x.wrapping_sub(std::mem::replace(acc, x));
            }
            if n == 0 {
                let old = self.taps[0];
                self.taps = [self.taps[1], x];
                x = x.wrapping_add(old);
            }
            let order = if n == 0 { 4 } else { n as u32 };
            if !self.warm && self.count < rate * order + delay {
                return None;
            }
            self.count = 0;
            self.warm = true;
        }
        self.sum = self.sum.wrapping_add(x);
        self.added += 1;
        if self.added <= fcr & 255 {
            return None;
        }
        self.added = 0;
        Some(std::mem::take(&mut self.sum))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Wire {
    clock: bool,
    data: bool,
    synced: bool,
    edge: Option<Tick>,
    mid: Option<Tick>,
    due: Option<Tick>,
    period: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Channel {
    wire: Wire,
    r: [u32; 5],
    last: bool,
    same: u16,
    watchdog: Cic,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Filter {
    r: [u32; 15],
    injected: u8,
    regular: u8,
    delayed: bool,
    cic: Cic,
}
impl Default for Filter {
    fn default() -> Self {
        let mut r = [0; 15];
        r[2] = 0xff0000;
        r[4] = 1;
        r[12] = 0x80000000;
        r[13] = 0x7fffff00;
        Self {
            r,
            injected: 0,
            regular: 0,
            delayed: false,
            cic: Default::default(),
        }
    }
}

const REG: u32 = 1 << 14;
const INJ: u32 = 1 << 13;
impl Filter {
    fn selected_regular(&self) -> u8 {
        (self.r[0] >> 24 & 7) as u8
    }
    fn start(&mut self, cmd: u32) {
        if self.r[0] & 1 == 0 {
            return;
        }
        if cmd & 2 != 0 && self.r[2] & INJ == 0 {
            if self.injected == 0 || self.r[0] & 16 != 0 {
                self.injected = self.r[4] as u8;
            }
            if self.injected != 0 {
                self.r[2] |= INJ;
                self.cic = Cic::default();
            }
        }
        if cmd & 0x20000 != 0 && self.r[2] & REG == 0 {
            self.r[2] |= REG;
            self.regular = self.selected_regular();
            if self.r[2] & INJ == 0 {
                self.cic = Cic::default();
            }
        }
        self.delayed |= self.r[2] & (REG | INJ) == (REG | INJ);
    }
    fn compare(&mut self, ch: usize, value: i32) {
        if self.r[1] & (1 << (16 + ch)) == 0 {
            return;
        }
        if value > (self.r[8] as i32 >> 8) {
            self.r[10] |= 256 << ch;
        }
        if value < (self.r[9] as i32 >> 8) {
            self.r[10] |= 1 << ch;
        }
        if self.r[10] != 0 {
            self.r[2] |= 16;
        }
    }
    fn input(&mut self, ch: usize, x: i64, offset: u32) {
        let reg = usize::from(self.r[2] & INJ == 0);
        let channel = if reg == 1 {
            u32::from(self.regular)
        } else {
            self.injected.trailing_zeros()
        };
        if self.r[2] & (INJ | REG) == 0 || channel as usize != ch {
            return;
        }
        let Some(sum) = self.cic.input(self.r[5], x) else {
            return;
        };
        let shift = offset >> 3 & 31;
        let rounded = if shift == 0 {
            sum
        } else {
            sum.wrapping_add(1 << (shift - 1)) >> shift
        };
        let value = rounded
            .saturating_sub(i64::from(offset as i32 >> 8))
            .clamp(-8388608, 8388607) as i32;
        let word = (value as u32) << 8 | channel;
        if self.r[0] & (1 << 30) == 0 {
            self.compare(ch, value);
        }
        if self.r[1] & (256 << ch) != 0 {
            if value > self.r[12] as i32 >> 8 {
                self.r[12] = word;
            }
            if value < self.r[13] as i32 >> 8 {
                self.r[13] = word;
            }
        }
        if self.r[2] & (1 << reg) != 0 {
            self.r[2] |= 4 << reg;
        }
        self.r[6 + reg] = word;
        if reg == 1 && std::mem::take(&mut self.delayed) {
            self.r[7] |= 1 << 4;
        }
        self.r[2] |= 1 << reg;
        if reg == 0 {
            self.injected &= self.injected - 1;
            if self.r[0] & 16 == 0 || self.injected == 0 {
                self.r[2] &= !INJ;
            }
        } else if self.r[0] & (1 << 18) == 0 {
            self.r[2] &= !REG;
        }
        // RCH writes select the next window, including a restart after an injection.
        let next = self.selected_regular();
        if reg == 0 || self.r[0] & (1 << 29) == 0 || self.regular != next {
            self.cic = Cic::default();
        }
        self.regular = next;
    }
}

/// The board supplies one decoded serial clock edge or signed parallel sample per call.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Dfsdm {
    paused: Option<Tick>,
    channels: [Channel; 8],
    filters: [Filter; 4],
}
impl Dfsdm {
    pub fn triggers(&self) -> impl Iterator<Item = (usize, u32)> + '_ {
        self.filters.iter().enumerate().filter_map(|(i, f)| {
            let cr = f.r[0];
            (cr & 1 != 0 && cr & 0x6000 != 0).then_some((i, cr >> 8 & 31))
        })
    }
    pub fn edges(&mut self, edge: impl Fn(usize, u32) -> u32) {
        for (i, f) in self.filters.iter_mut().enumerate() {
            let cr = f.r[0];
            let polarity = cr >> 13 & 3;
            if cr & 1 != 0 && polarity != 0 && polarity & edge(i, cr >> 8 & 31) != 0 {
                f.start(2);
            }
        }
    }
    pub fn gate(&mut self, enabled: bool, now: Tick) {
        if enabled {
            if let Some(t) = self.paused.take() {
                self.freeze(now.0.saturating_sub(t.0));
            }
        } else if self.paused.is_none() && self.deadline().is_some() {
            self.paused = Some(now);
        }
    }
    pub fn valid_at(&self, now: Tick, enabled: bool) -> bool {
        let at = self.paused.unwrap_or(now);
        at <= now
            && (!enabled || self.paused.is_none())
            && self.valid()
            && self.channels.iter().enumerate().all(|(i, c)| {
                c.wire.period <= 512
                    && c.wire.edge.is_none_or(|t| t <= at)
                    && c.wire.mid.is_none_or(|t| t <= at)
                    && c.wire.due.is_none_or(|t| {
                        t > at && self.enabled(i, 0) && (enabled || self.paused.is_some())
                    })
            })
    }
    pub fn valid(&self) -> bool {
        self.filters.iter().all(|f| {
            f.regular < 8
                && (!f.delayed || f.r[2] & REG != 0)
                && f.r[5] >> 29 <= 5
                && f.cic.added <= 255
                && f.cic.count < 5126
        }) && self
            .channels
            .iter()
            .all(|c| c.watchdog.count < 5126 && c.watchdog.added <= 255)
    }
    pub fn irq(&self, i: usize) -> bool {
        let r = &self.filters[i].r;
        r[1] & r[2] & 31 != 0
            || i == 0
                && (r[1] & 32 != 0 && r[2] >> 24 != 0
                    || r[1] & 64 != 0
                        && self
                            .channels
                            .iter()
                            .enumerate()
                            .any(|(ch, c)| c.r[0] & 64 != 0 && r[2] & (1 << (16 + ch)) != 0))
    }
    pub fn dma(&self, i: usize, regular: bool) -> bool {
        let r = &self.filters[i].r;
        let j = usize::from(regular);
        r[0] & (32 << (16 * j)) != 0 && r[2] & (1 << j) != 0
    }
    pub fn breaks(&self) -> u32 {
        let mut bits = 0;
        for (i, c) in self.channels.iter().enumerate() {
            if self.filters[0].r[2] & (1 << (24 + i)) != 0 {
                bits |= c.r[2] >> 12;
            }
        }
        for f in &self.filters {
            if f.r[10] >> 8 != 0 {
                bits |= f.r[8];
            }
            if f.r[10] & 255 != 0 {
                bits |= f.r[9];
            }
        }
        bits & 15
    }
    fn enabled(&self, ch: usize, mux: u32) -> bool {
        ch < 8
            && self.channels[0].r[0] >> 31 != 0
            && self.channels[ch].r[0] & 0x3080 == mux << 12 | 128
    }
    fn selected(&self, pin: usize, ch: usize) -> bool {
        self.enabled(ch, 0) && (ch + (self.channels[ch].r[0] >> 8 & 1) as usize) % 8 == pin
    }
    pub fn deadline(&self) -> Option<Tick> {
        self.channels.iter().filter_map(|c| c.wire.due).min()
    }
    pub fn freeze(&mut self, dt: u64) {
        for c in &mut self.channels {
            for t in [&mut c.wire.due, &mut c.wire.edge, &mut c.wire.mid]
                .into_iter()
                .flatten()
            {
                t.0 = t.0.saturating_add(dt);
            }
        }
    }
    pub fn sync(&mut self, now: Tick) {
        for ch in 0..8 {
            let c = &mut self.channels[ch];
            if let Some(t) = c.wire.due
                && t <= now
            {
                if c.wire.period != 0 {
                    c.wire.due = t.0.checked_add(c.wire.period).map(Tick);
                    let data = c.wire.data;
                    self.sample(ch, data);
                } else {
                    c.wire = Wire {
                        clock: c.wire.clock,
                        data: c.wire.data,
                        ..Wire::default()
                    };
                    self.filters[0].r[2] |= 1 << (16 + ch);
                }
            }
        }
    }
    /// Input transition at the current board tick. The divider converts SYSCLK periods to CPU ticks.
    pub fn pins(&mut self, pin: usize, clock: bool, data: bool, now: Tick, divider: u64) {
        if pin >= 8 {
            return;
        }
        let div = u64::from(self.channels[0].r[0] >> 16 & 255) + 1;
        let ticks = |n: u64| n.div_ceil(divider.max(1));
        for ch in [pin, (pin + 7) % 8] {
            if !self.selected(pin, ch) {
                continue;
            }
            let c = &mut self.channels[ch];
            let cr = c.r[0];
            let mode = cr & 3;
            let source = cr >> 2 & 3;
            let w = &mut c.wire;
            let prev_clock = std::mem::replace(&mut w.clock, clock);
            let prev_data = std::mem::replace(&mut w.data, data);
            if mode < 2 && source != 0 {
                if div > 1 && w.period == 0 {
                    let cycles = if source == 1 { div } else { 2 * div };
                    let falling = source == 2 || source == 1 && mode == 1;
                    w.period = ticks(cycles);
                    let first = if falling { cycles - div / 2 } else { cycles };
                    w.due = now.0.checked_add(ticks(first)).map(Tick);
                    w.synced = true;
                }
                continue;
            }
            let bit = if mode < 2 {
                if prev_clock == clock {
                    continue;
                }
                w.synced = true;
                if cr & 64 != 0 && div > 1 {
                    w.due = now.0.checked_add(ticks(8 * div)).map(Tick);
                }
                if clock != (mode == 0) {
                    continue;
                }
                data
            } else {
                if prev_data == data || div == 1 {
                    continue;
                }
                let old = w.edge.replace(now);
                w.due = now.0.checked_add(ticks(2 * div)).map(Tick);
                // A long interval identifies a mid-bit edge. Ignore half-bit boundary transitions.
                let Some(prev) = w.mid.or(old) else { continue };
                let delta = now.0.saturating_sub(prev.0).saturating_mul(divider);
                if delta <= div {
                    continue;
                }
                if delta >= 2 * (div - 1) {
                    w.mid = None;
                    w.synced = false;
                    self.filters[0].r[2] |= 1 << (16 + ch);
                    continue;
                }
                w.mid = Some(now);
                w.synced = true;
                data == (mode == 3)
            };
            self.sample(ch, bit);
        }
    }
    pub fn serial(&mut self, pin: usize, bit: bool) {
        self.serial_at(pin, bit, Tick(0), 1);
    }
    pub fn serial_at(&mut self, pin: usize, bit: bool, now: Tick, divider: u64) {
        if pin >= 8 {
            return;
        }
        let div = u64::from(self.channels[0].r[0] >> 16 & 255) + 1;
        for ch in [pin, (pin + 7) % 8] {
            if !self.selected(pin, ch) {
                continue;
            }
            let c = &mut self.channels[ch];
            c.wire.synced = true;
            if c.r[0] & 64 != 0 && div > 1 {
                let n = if c.r[0] & 2 == 0 { 8 } else { 2 };
                c.wire.due = now
                    .0
                    .checked_add((n * div).div_ceil(divider.max(1)))
                    .map(Tick);
            }
            self.sample(ch, bit);
        }
    }
    fn sample(&mut self, ch: usize, bit: bool) {
        let c = &mut self.channels[ch];
        c.same = if bit == c.last {
            c.same.saturating_add(1)
        } else {
            1
        };
        c.last = bit;
        if c.r[0] & 32 != 0 && u32::from(c.same) >= c.r[2] & 255 {
            self.filters[0].r[2] |= 1 << (24 + ch);
        }
        let x = if bit { 1 } else { -1 };
        let aw = (c.r[2] >> 22 & 3) << 29 | c.r[2] & 0x1f0000;
        if let Some(v) = c.watchdog.input(aw, x) {
            c.r[3] = v as u32 & 65535;
            for f in &mut self.filters {
                if f.r[0] >> 30 & 1 != 0 {
                    f.compare(ch, v as i32);
                }
            }
        }
        self.feed(ch, x);
    }
    pub fn parallel(&mut self, ch: usize, x: i16) {
        if self.enabled(ch, 2) {
            self.feed(ch, i64::from(x));
        }
    }
    pub fn adc(&mut self, ch: usize, x: i16) -> bool {
        if !self.enabled(ch, 1) {
            return false;
        }
        self.channels[ch].r[4] = u32::from(x as u16);
        self.feed(ch, i64::from(x));
        true
    }
    fn feed(&mut self, ch: usize, x: i64) {
        for f in &mut self.filters {
            f.input(ch, x, self.channels[ch].r[1]);
        }
    }
    pub fn read(&mut self, off: u32) -> u32 {
        let i = off as usize;
        if i < 256 {
            return self.channels[i / 32]
                .r
                .get(i % 32 / 4)
                .copied()
                .unwrap_or(0);
        }
        let Some(f) = self.filters.get_mut((i - 256) / 128) else {
            return 0;
        };
        let k = i % 128 / 4;
        let value = f.r.get(k).copied().unwrap_or(0);
        match k {
            6 | 7 => f.r[2] &= !(1 << (k - 6)),
            12 => f.r[12] = 0x80000000,
            13 => f.r[13] = 0x7fffff00,
            _ => {}
        }
        value
    }
    pub fn write(&mut self, off: u32, v: u32, lanes: u32, adc: bool) -> Result<(), &'static str> {
        let i = off as usize;
        if i < 256 {
            let ch = i / 32;
            let global = self.channels[0].r[0];
            let c = &mut self.channels[ch];
            match i % 32 {
                0 => {
                    let val =
                        super::merge(c.r[0], v, lanes, if ch == 0 { 0xc0fff1ef } else { 0xf1ef });
                    if val & 0x3000 == 0x3000 || (!adc && val & 0x3000 == 0x1000) {
                        return Err("reserved DFSDM input");
                    }
                    let clk = if ch == 0 { val } else { global };
                    if val & 0x80 != 0
                        && val & 0x3000 == 0
                        && val & 0x4e != 0
                        && (clk & 0xff0000 == 0 || clk & (1 << 30) != 0)
                    {
                        return Err("DFSDM serial clock requires a SYSCLK divider");
                    }
                    if val & 0xc000 == 0xc000 {
                        return Err("reserved DFSDM packing");
                    }
                    if val & 128 == 0 {
                        c.wire = Wire::default();
                        self.filters[0].r[2] |= 1 << (16 + ch);
                        c.watchdog = Default::default();
                        c.same = 0;
                    }
                    c.r[0] = val;
                    if ch == 0 && val >> 31 == 0 {
                        for c in &mut self.channels {
                            c.wire = Wire::default();
                        }
                        self.filters[0].r[2] |= 0xff0000;
                    }
                }
                4 => c.r[1] = super::merge(c.r[1], v, lanes, !7),
                8 => c.r[2] = super::merge(c.r[2], v, lanes, 0xdf_f0ff),
                16 => {
                    let pack = c.r[0] >> 14 & 3;
                    self.parallel(ch, v as i16);
                    if pack != 0 {
                        self.parallel(ch + usize::from(pack == 2), (v >> 16) as i16);
                    }
                }
                12 => {}
                _ => return Err("reserved DFSDM channel register"),
            }
            return Ok(());
        }
        let index = (i - 256) / 128;
        let f = self.filters.get_mut(index).ok_or("reserved DFSDM filter")?;
        let k = i % 128 / 4;
        match k {
            0 => {
                let mask = if adc { 0x672c7f39 } else { 0x672c6739 };
                let cr = super::merge(f.r[0], v, lanes, mask);
                if adc && cr & 0x6000 != 0 && !matches!(cr >> 8 & 31, 0..=10 | 24..=28) {
                    return Err("reserved DFSDM injected trigger");
                }
                if cr & 1 == 0 {
                    f.r[2] &= !(REG | INJ);
                    f.injected = 0;
                    f.delayed = false;
                    f.cic = Cic::default();
                } else if f.r[0] & !cr & (1 << 18) != 0 {
                    f.r[2] &= !REG;
                    f.delayed = false;
                    if f.r[2] & INJ == 0 {
                        f.cic = Cic::default();
                    }
                }
                f.r[0] = cr;
                let cmd = v & lanes & 0x20002;
                f.start(cmd);
                if index == 0 {
                    for other in &mut self.filters[1..] {
                        other.start(cmd & (other.r[0] >> 2));
                    }
                }
            }
            1 => f.r[1] = super::merge(f.r[1], v, lanes, 0xffff7f),
            3 => {
                f.r[2] &= !(v & lanes & 0xffff000c);
                if index == 0 {
                    for (ch, c) in self.channels.iter().enumerate() {
                        if !c.wire.synced {
                            f.r[2] |= 1 << (16 + ch);
                        }
                    }
                }
            }
            4 => {
                f.r[4] = super::merge(f.r[4], v, lanes, 255);
                if f.r[0] & 16 == 0 && lanes & 255 != 0 && f.r[2] & INJ == 0 {
                    f.injected = 0;
                }
            }
            5 if f.r[0] & 1 == 0 => {
                let fcr = super::merge(f.r[5], v, lanes, 0xe3ff00ff);
                if fcr >> 29 > 5 {
                    return Err("reserved DFSDM sinc order");
                }
                f.r[5] = fcr;
            }
            8 | 9 => f.r[k] = super::merge(f.r[k], v, lanes, 0xffffff0f),
            11 => {
                f.r[10] &= !(v & lanes);
                if f.r[10] == 0 {
                    f.r[2] &= !16;
                }
            }
            2 | 5..=7 | 10 | 12..=14 => {}
            _ => return Err("reserved DFSDM filter register"),
        }
        Ok(())
    }
}
