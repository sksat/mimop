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
        for (t, _) in self.pending.iter_mut().flatten() {
            t.0 = t.0.saturating_add(dt);
        }
    }
    pub fn deadline(&self) -> Option<Tick> {
        if self.paused.is_some() {
            return None;
        }
        self.pending.iter().flatten().map(|p| p.0).min()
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
            52 => self.dma.status(),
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
        decode: fn(u32) -> Option<Trigger>,
    ) -> Result<(), &'static str> {
        self.sync(now);
        match off {
            0 => {
                if v & mask & 0x40004000 != 0 {
                    return Err("unsupported: DAC calibration");
                }
                let cr = v & mask;
                let [a, b] = [cr, cr >> 16].map(decode);
                let (Some(a), Some(b)) = (a, b) else {
                    return Err("unsupported: DAC trigger");
                };
                self.triggers = [a, b];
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
            56 => return Err("unsupported: DAC calibration"),
            60 => {
                if v & 0x40004 != 0 {
                    return Err("unsupported: DAC sample and hold");
                }
                for shift in [0, 16] {
                    if (self.cr >> shift) & 1 == 0 {
                        self.mcr = (self.mcr & !(3 << shift)) | (v & (3 << shift));
                    }
                }
            }
            _ => return Err("unsupported: DAC sample and hold"),
        }
        Ok(())
    }
    pub fn voltage(&self, i: usize, internal: bool, reference: u32) -> Option<u32> {
        let mode = self.mcr >> (16 * i) & 3;
        let connected = if internal { mode & 1 != 0 } else { mode != 3 };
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
