//! Trigger-driven DAC waveform generators (RM0433 §§26.4.9–10).
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Wave {
    noise: u32,
    triangle: u32,
    descending: bool,
}

impl Default for Wave {
    fn default() -> Self {
        Self {
            noise: 0xaaa,
            triangle: 0,
            descending: false,
        }
    }
}
impl Wave {
    pub fn valid(&self) -> bool {
        self.noise <= 4095 && self.triangle <= 4095 && (!self.descending || self.triangle != 0)
    }
    pub fn trigger(&mut self, cr: u32, data: u32) -> u32 {
        let limit = (1 << (((cr >> 8) & 15).min(11) + 1)) - 1;
        let delta = match cr >> 6 & 3 {
            0 => 0,
            1 => {
                let output = self.noise & limit;
                // Figure 211 feeds the parity of stages 6, 4, 1, 0 into stage 11.
                let bit = if self.noise == 0 {
                    1
                } else {
                    (self.noise & 0x53).count_ones() & 1
                };
                self.noise = (self.noise >> 1) | (bit << 11);
                output
            }
            _ => {
                if self.descending || self.triangle >= limit {
                    self.triangle -= 1;
                    self.descending = self.triangle != 0;
                } else {
                    self.triangle += 1;
                    self.descending = self.triangle == limit;
                }
                self.triangle
            }
        };
        (data + delta).min(4095)
    }
}
fn fields(offset: u32) -> impl Iterator<Item = (usize, u32, u32, u32)> {
    let group = (offset - 8) / 12;
    let (width, shift, lsb, mask) = match (offset - 8) % 12 {
        0 => (16, 0, 0, 4095),
        4 => (16, 4, 0, 4095),
        _ => (8, 0, 4, 255),
    };
    (0..2)
        .filter(move |&i| group == 2 || group == i)
        .map(move |i| {
            let pos = shift + if group == 2 { i * width } else { 0 };
            (i as usize, pos, lsb, mask)
        })
}

use mimop::time::Tick;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Trigger {
    #[default]
    Direct,
    Software,
    Timer(usize),
    Exti9,
    Lptim(usize),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Dac {
    buffer: Buffer,
    pub dma: Dma,
    cr: u32,
    mcr: u32,
    holding: [u32; 2],
    output: [u32; 2],
    waves: [Wave; 2],
    triggers: [Trigger; 2],
    pending: [Option<(Tick, u32)>; 2],
    paused: Option<Tick>,
}

impl Dac {
    pub fn check_hold_clock(&self, ready: bool) -> Result<(), &'static str> {
        Buffer::check_hold_clock(self.cr, self.mcr, ready)
    }

    pub fn irq(&self) -> bool {
        self.dma.irq(self.cr)
    }
    pub fn valid(&self, now: Tick, decode: fn(u32) -> Option<Trigger>) -> bool {
        self.paused.is_none_or(|t| t <= now)
            && (0..2).all(|i| {
                self.holding[i] <= 4095
                    && self.output[i] <= 4095
                    && self.waves[i].valid()
                    && decode(self.cr >> (16 * i)) == Some(self.triggers[i])
                    && self.pending[i]
                        .is_none_or(|(t, v)| v <= 4095 && t > self.paused.unwrap_or(now))
            })
    }
    pub fn enabled(&mut self, on: bool, now: Tick) {
        if !on {
            self.paused.get_or_insert(now);
        } else if let Some(t) = self.paused.take() {
            self.freeze(now.0 - t.0);
        }
    }
    pub fn freeze(&mut self, dt: u64) {
        self.buffer.freeze(dt);
        for (t, _) in self.pending.iter_mut().flatten() {
            t.0 = t.0.saturating_add(dt);
        }
    }
    pub fn deadline(&self) -> Option<Tick> {
        if self.paused.is_some() {
            return None;
        }
        self.pending
            .iter()
            .flatten()
            .map(|p| p.0)
            .chain(self.buffer.deadline())
            .min()
    }
    pub fn watches(&self, t: Trigger) -> bool {
        self.triggers.contains(&t)
    }
    pub fn timers(&self) -> impl Iterator<Item = usize> + '_ {
        self.triggers.iter().filter_map(|trig| match trig {
            Trigger::Timer(i) if self.paused.is_none() => Some(*i),
            _ => None,
        })
    }
    pub fn sync(&mut self, now: Tick) {
        if self.paused.is_some() {
            return;
        }
        self.buffer.sync(now, self.cr);
        for i in 0..2 {
            if let Some((t, val)) = self.pending[i]
                && t <= now
            {
                self.output[i] = val;
                self.pending[i] = None;
            }
        }
    }
    pub fn signal(&mut self, trigger: Trigger, now: Tick, div: u32) -> Result<(), &'static str> {
        if self.paused.is_some() {
            return Ok(());
        }
        for i in 0..2 {
            if self.triggers[i] == trigger && self.cr >> (16 * i) & 1 != 0 {
                self.dma.trigger(self.cr, i);
                self.schedule(i, now, 3 * div)?;
            }
        }
        Ok(())
    }
    fn schedule(&mut self, i: usize, now: Tick, delay: u32) -> Result<(), &'static str> {
        if self.pending[i].is_some() {
            return Err("unsupported: DAC overlapping triggers");
        }
        let value = if self.triggers[i] == Trigger::Direct {
            self.holding[i]
        } else {
            self.waves[i].trigger(self.cr >> (16 * i), self.holding[i])
        };
        self.pending[i] = Some((Tick(now.0.saturating_add(u64::from(delay))), value));
        Ok(())
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0 => self.cr,
            8..=40 => fields(off).fold(0, |v, (i, pos, lsb, mask)| {
                v | ((self.holding[i] >> lsb) & mask) << pos
            }),
            44 => self.output[0],
            48 => self.output[1],
            52 => self.dma.status() | self.buffer.read(52),
            56 | 64..=76 => self.buffer.read(off),
            60 => self.mcr,
            _ => 0,
        }
    }
    pub fn write(
        &mut self,
        off: u32,
        v: u32,
        now: Tick,
        div: u32,
        mask: u32,
        hz: u32,
        decode: fn(u32) -> Option<Trigger>,
    ) -> Result<(), &'static str> {
        self.sync(now);
        match off {
            0 => {
                let cr = v & mask;
                let [a, b] = [cr, cr >> 16].map(decode);
                let (Some(a), Some(b)) = (a, b) else {
                    return Err("unsupported: DAC trigger");
                };
                self.triggers = [a, b];
                self.buffer.write(0, cr, self.cr, self.mcr, now, hz);
                self.cr = cr;
                self.dma.configure(cr);
                for (i, wave) in self.waves.iter_mut().enumerate() {
                    if cr >> (16 * i) & 0xc0 == 0 {
                        *wave = Wave::default();
                    }
                }
            }
            4 => {
                for i in 0..2 {
                    if v & (1 << i) != 0 && self.triggers[i] == Trigger::Software {
                        self.schedule(i, now, div)?;
                    }
                }
            }
            8..=40 => {
                for (i, pos, lsb, mask) in fields(off) {
                    self.dma.acknowledge(i);
                    self.holding[i] = ((v >> pos) & mask) << lsb;
                    if self.triggers[i] == Trigger::Direct {
                        self.schedule(i, now, div)?;
                    }
                }
            }
            44 | 48 => {}
            52 => self.dma.clear(v),
            56 | 64..=76 => self.buffer.write(off, v, self.cr, self.mcr, now, hz),
            60 => {
                for shift in [0, 16] {
                    if (self.cr >> shift) & 0x4001 == 0 {
                        self.mcr = (self.mcr & !(7 << shift)) | (v & (7 << shift));
                    }
                }
            }
            _ => return Err("unsupported: DAC sample and hold"),
        }
        Ok(())
    }
    pub fn voltage(&self, i: usize, internal: bool, reference: u32) -> Option<u32> {
        let mode = self.mcr >> (16 * i) & 7;
        let connected = Buffer::connected(mode, internal);
        (connected && self.cr >> (16 * i) & 1 != 0)
            .then(|| (self.output[i] * reference + 2047) / 4095)
    }
}

/// One outstanding request per channel, never a queue (RM0433 §26.4.8).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Dma {
    pending: u32,
    status: u32,
}
impl Dma {
    pub fn configure(&mut self, cr: u32) {
        self.pending &= cr;
    }
    pub fn trigger(&mut self, cr: u32, i: usize) {
        let bit = 0x1000 << (16 * i);
        if cr & bit == 0 || self.status & (bit << 1) != 0 {
            return;
        }
        if self.pending & bit != 0 {
            self.status |= bit << 1;
            self.pending &= !bit;
        } else {
            self.pending |= bit;
        }
    }
    pub fn request(&self, i: usize) -> bool {
        self.pending & (0x1000 << (16 * i)) != 0
    }
    pub fn acknowledge(&mut self, i: usize) {
        self.pending &= !(0x1000 << (16 * i));
    }
    pub fn status(&self) -> u32 {
        self.status
    }
    pub fn clear(&mut self, v: u32) {
        self.status &= !v;
    }
    pub fn irq(&self, cr: u32) -> bool {
        self.status & cr != 0
    }
    pub fn destination(i: usize, addr: u32) -> bool {
        let off = addr.wrapping_sub(0x40007400);
        off.is_multiple_of(4)
            && ((8 + 12 * i as u32..=16 + 12 * i as u32).contains(&off) || (32..=40).contains(&off))
    }
}

/// RM0433 §26.7.14–20. An ideal hold capacitor never droops between refreshes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Buffer {
    trim: u32,
    sample: [u32; 2],
    hold: u32,
    refresh: u32,
    status: u32,
    ready: [Option<Tick>; 2],
}
impl Default for Buffer {
    fn default() -> Self {
        Self {
            trim: 0x100010,
            sample: [0; 2],
            hold: 0x10001,
            refresh: 0x10001,
            status: 0,
            ready: [None; 2],
        }
    }
}
impl Buffer {
    pub fn check_hold_clock(cr: u32, mcr: u32, ready: bool) -> Result<(), &'static str> {
        if !ready && cr & (mcr >> 2) & 0x10001 != 0 {
            return Err("unsupported: DAC sample and hold requires LSI");
        }
        Ok(())
    }

    pub fn deadline(&self) -> Option<Tick> {
        self.ready.into_iter().flatten().min()
    }
    pub fn freeze(&mut self, dt: u64) {
        for t in self.ready.iter_mut().flatten() {
            t.0 = t.0.saturating_add(dt);
        }
    }
    pub fn sync(&mut self, now: Tick, cr: u32) {
        for i in 0..2 {
            if self.ready[i].is_some_and(|t| t <= now) {
                let s = 16 * i;
                self.ready[i] = None;
                self.status &= !(0xc000 << s);
                if cr >> s & 0x4000 != 0 && self.trim >> s & 31 >= 16 {
                    self.status |= 0x4000 << s;
                }
            }
        }
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            52 => self.status,
            56 => self.trim,
            64 => self.sample[0],
            68 => self.sample[1],
            72 => self.hold,
            76 => self.refresh,
            _ => 0,
        }
    }
    pub fn write(&mut self, off: u32, v: u32, cr: u32, mcr: u32, now: Tick, hz: u32) {
        for i in 0..2 {
            let s = i * 16;
            let active = cr >> s & 0x4001;
            let field = v >> s;
            let busy = 0x8000 << s;
            let mut sample = false;
            let mut calibrate = false;
            match off {
                0 if field & 0x4001 != active => {
                    self.ready[i] = None;
                    self.status &= !(0xc000 << s);
                    calibrate = field & 0x4000 != 0;
                    sample = field & 1 != 0 && mcr >> s & 4 != 0;
                }
                56 if active & 1 == 0 => {
                    self.trim = (self.trim & !(31 << s)) | (v & (31 << s));
                    calibrate = active != 0;
                }
                64 | 68 if off == 64 + i as u32 * 4 && self.status & busy == 0 => {
                    self.sample[i] = v & 1023;
                    sample = active == 1 && mcr >> s & 4 != 0;
                }
                72 if active == 0 => self.hold = (self.hold & !(1023 << s)) | (v & (1023 << s)),
                76 if active == 0 => self.refresh = (self.refresh & !(255 << s)) | (v & (255 << s)),
                _ => {}
            }
            if sample {
                self.status |= busy;
                self.ready[i] = Some(Tick(
                    now.0.saturating_add((3 * u64::from(hz)).div_ceil(32000)),
                ));
            }
            if calibrate {
                self.ready[i] = Some(Tick(now.0.saturating_add(u64::from(hz).div_ceil(20000))));
            }
        }
    }
    pub fn connected(mode: u32, internal: bool) -> bool {
        if internal {
            matches!(mode, 1 | 3 | 5..=7)
        } else {
            !matches!(mode, 3 | 7)
        }
    }
}
