//! SAI serial blocks. The caller supplies bit strobes or biphase unit intervals.
mod compand;
mod pads;
use crate::ip::gpio::{GpioPort, GpioPortInstance};
use mimop::{
    components::audio::{AudioPort, AudioSample},
    time::Tick,
};
pub use pads::component_pad;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
const EN: u32 = 1 << 16;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sai {
    pdm: Pdm,
    global: u32,
    blocks: [Block; 2],
}
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct Pins {
    pub fs: bool,
    pub sd: bool,
    pub released: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Block {
    cfg: [u32; 5],
    flags: u32,
    fifo: VecDeque<u32>,
    port: Option<AudioPort>,
    pins: Pins,
    bit: u16,
    word: u32,
    frame: u16,
    stop: bool,
    not_ready: bool,
    queued: bool,
    muted: bool,
    history: [u32; 2],
    nonzero: bool,
    silent: u8,
}
impl Default for Block {
    fn default() -> Self {
        Self {
            cfg: [64, 0, 7, 0, 0],
            flags: 0,
            fifo: Default::default(),
            port: None,
            pins: Pins::default(),
            bit: 0,
            word: 0,
            frame: 0,
            stop: false,
            not_ready: false,
            queued: false,
            muted: false,
            history: [0; 2],
            nonzero: false,
            silent: 0,
        }
    }
}
impl Block {
    fn rx(&self) -> bool {
        self.cfg[0] & 1 != 0
    }
    fn protocol(&self) -> u32 {
        self.cfg[0] >> 2 & 3
    }
    fn width(&self) -> u16 {
        [0, 0, 8, 10, 16, 20, 24, 32][(self.cfg[0] >> 5 & 7) as usize]
    }
    fn length(&self) -> u16 {
        match self.protocol() {
            1 => 128,
            2 => 256,
            _ => (self.cfg[2] & 255) as u16 + 1,
        }
    }
    fn slot(&self) -> u16 {
        match self.cfg[3] >> 6 & 3 {
            0 => self.width(),
            1 => 16,
            2 => 32,
            _ => 0,
        }
    }
    /// Slots of a free-protocol frame. Bits after the last one are padding.
    fn slots(&self) -> u16 {
        (self.cfg[3] >> 8 & 15) as u16 + 1
    }
    /// A master needs a whole number of MCLK periods in each bit (RM0433 §51.4.6).
    fn wrong_clock(&self) -> bool {
        let n = self.length();
        self.cfg[0] & (2 | 1 << 19) == 0 && self.protocol() == 0 && (n < 8 || !n.is_power_of_two())
    }
    fn check(&self) -> Result<(), &'static str> {
        if self.cfg[1] & 7 > 4 || self.cfg[0] >> 10 & 3 == 3 {
            return Err("reserved SAI threshold or synchronization");
        }
        if self.protocol() == 0 && self.cfg[1] & 0xc000 == 0x4000 {
            return Err("reserved SAI companding");
        }
        match self.protocol() {
            0 => {
                if self.width() == 0
                    || self.width() + (self.cfg[3] & 31) as u16 > self.slot()
                    || self.slot() * self.slots() > self.length()
                {
                    return Err("invalid SAI frame or slot size");
                }
            }
            1 if self.cfg[0] & 3072 != 0 => return Err("SPDIF requires asynchronous SAI"),
            1 if self.cfg[0] & 3 == 0 => {}
            2 if matches!(self.width(), 16 | 20) => {}
            _ => return Err("invalid SAI protocol or width"),
        }
        Ok(())
    }
    fn status(&self) -> u32 {
        let level = match self.fifo.len() {
            0 => 0,
            8 => 5,
            n if self.rx() => 1 + n / 2,
            n => n.div_ceil(2),
        } as u32;
        let request = (level > (self.cfg[1] & 7)) == self.rx();
        self.flags | level << 16 | u32::from(request) << 3
    }
    fn read(&mut self, i: usize) -> u32 {
        match i {
            0..=4 => self.cfg[i],
            5 => self.status(),
            7 => self.fifo.pop_front().unwrap_or_default(),
            _ => 0,
        }
    }
    fn write(&mut self, i: usize, v: u32, lanes: u32) -> Result<(), &'static str> {
        match i {
            0..=4 => {
                let mut mask = lanes & [0x7fb3fef, 0xffff, 0x77fff, 0xffff0fdf, 127][i];
                if self.cfg[0] & EN != 0 {
                    mask &= match i {
                        0 => EN | 1 << 17,
                        1 => 0x3fff,
                        4 => 127,
                        _ => 0,
                    };
                }
                if i == 0 && mask & EN != 0 && v & EN == 0 && self.bit != 0 {
                    self.stop = true;
                    mask &= !EN;
                }
                if i == 1 && mask & v & 8 != 0 {
                    self.fifo.clear();
                }
                let enabled = self.cfg[0] & EN != 0;
                self.cfg[i] = self.cfg[i] & !mask | v & mask;
                if i == 0 && self.protocol() == 1 {
                    self.cfg[0] &= !3;
                    if !enabled {
                        // Restart with B even after a mid-block underrun.
                        self.frame = 0;
                    }
                }
                self.cfg[1] &= !8;
                if self.cfg[0] & EN == 0 {
                    self.silent = 0;
                    self.nonzero = false;
                } else if self.protocol() == 0 && self.cfg[1] & 0x8000 != 0 {
                    self.cfg[0] = self.cfg[0] & !224 | 64;
                }
                if self.cfg[0] & EN != 0 && self.wrong_clock() {
                    self.cfg[0] &= !EN;
                    self.flags |= 4;
                } else if self.cfg[0] & EN != 0
                    && let Err(e) = self.check()
                {
                    self.cfg[0] &= !EN;
                    return Err(e);
                }
            }
            6 => self.flags &= !(lanes & v & 0x77),
            7 if !self.rx() && self.fifo.len() < 8 => self.fifo.push_back(v & lanes),
            _ => {}
        }
        Ok(())
    }
    fn transmit(&mut self) -> u32 {
        let Some(v) = self.fifo.pop_front() else {
            self.flags |= 1;
            return 0;
        };
        v
    }
    fn spdif(&mut self) {
        let bit = self.bit % 64;
        if bit == 0 {
            let v = self.transmit() & 0x7ffffff;
            self.word = v | (v.count_ones() & 1) << 27;

            self.pins.fs = self.pins.sd;
            self.pins.sd = !self.pins.fs;
        } else if bit < 8 {
            let code = if self.bit >= 64 {
                0xe4
            } else if self.frame == 0 {
                0xe8
            } else {
                0xe2
            };
            self.pins.sd = self.pins.fs ^ (code & (128 >> bit) != 0);
        } else if bit.is_multiple_of(2) || self.word & (1 << ((bit - 8) / 2)) != 0 {
            self.pins.sd = !self.pins.sd;
        }
    }
    fn shift(&mut self, sd: bool, now: Tick) {
        if self.bit == 0 {
            self.muted = self.cfg[1] & 32 != 0;
        }
        let ac = self.protocol() == 2;
        let (slot, pos, end, width, offset) = if ac {
            self.pins.fs = self.bit < 16;
            if self.bit < 16 {
                (0, self.bit, 16, 16, 0)
            } else {
                (
                    1 + (self.bit - 16) / 20,
                    (self.bit - 16) % 20,
                    20,
                    self.width(),
                    0,
                )
            }
        } else {
            let fr = self.cfg[2];
            let phase = (self.bit + ((fr >> 18) & 1) as u16) % self.length();
            self.pins.fs = (phase <= ((fr >> 8) & 127) as u16) == (fr & (1 << 17) != 0);
            (
                self.bit / self.slot(),
                self.bit % self.slot(),
                self.slot(),
                self.width(),
                (self.cfg[3] & 31) as u16,
            )
        };
        self.pins.released = false;
        if !ac && slot >= self.slots() {
            self.pins.sd = false;
            self.pins.released = self.cfg[1] & 16 != 0;
            return;
        }
        if (!ac || slot != 0) && (self.cfg[3] & (1 << (16 + slot)) == 0 || ac && self.not_ready) {
            self.pins.sd = false;
            self.pins.released = self.cfg[1] & 16 != 0;
            return;
        }
        let mono = self.cfg[0] & 4096 != 0 && slot == 1;
        if pos == 0 {
            if self.rx() {
                let input = self
                    .port
                    .as_mut()
                    .and_then(|p| p.try_input(now, slot as u8));
                self.queued = input.is_some();
                self.word = input.unwrap_or_default() as u32;
            } else if !mono {
                let v = self.transmit();
                self.word = if self.muted {
                    if !ac && (self.cfg[3] >> 8 & 15) < 2 && self.cfg[1] & 64 != 0 {
                        self.history[slot as usize]
                    } else {
                        0
                    }
                } else {
                    let word = if ac && slot == 0 {
                        v & !4
                    } else {
                        self.compress(v)
                    };
                    if slot < 2 {
                        self.history[slot as usize] = word;
                    }
                    word
                };
            }
        }
        self.pins.sd = false;
        if (offset..offset + width).contains(&pos) {
            let i = if !ac && self.cfg[0] & 256 != 0 {
                pos - offset
            } else {
                width - 1 - (pos - offset)
            };
            if self.rx() {
                if !self.queued {
                    self.word |= u32::from(sd) << i;
                }
            } else {
                self.pins.sd = self.word & (1 << i) != 0;
            }
        }
        if pos >= offset + width && self.cfg[1] & 16 != 0 {
            let next = if self.bit - pos + end == self.length() {
                0
            } else {
                slot + 1
            };
            self.pins.released =
                !ac && next >= self.slots() || self.cfg[3] & (1 << (16 + next)) == 0;
        }
        if pos + 1 != end {
            return;
        }
        let value = self.word & (u32::MAX >> (32 - width));
        if self.rx() {
            self.nonzero |= value != 0;
            if ac && slot == 0 {
                self.not_ready = value & 0x8000 == 0;
                if self.not_ready {
                    self.flags |= 16;
                }
            }
            if !mono && !self.not_ready {
                if self.fifo.len() == 8 {
                    self.flags |= 1;
                } else {
                    self.fifo.push_back(self.expand(value));
                }
            }
        } else if let Some(p) = &mut self.port {
            p.capture(AudioSample {
                tick: now,
                channel: slot as u8,
                value: ((value << (32 - width)) as i32) >> (32 - width),
            });
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Pdm {
    cr: u32,
    delay: u32,
    latched_delay: u32,
    clocks: [Option<u8>; 2],
    data: [Option<u8>; 3],
    high: bool,
    levels: u8,
    history: [u16; 8],
    frame: u64,
    next: u64,
}
impl Pdm {
    // RM0433 Fig. 657. The two edges sample alternate microphones of each pair.
    fn bit(&mut self, pos: u16, length: u16) -> bool {
        let pairs = ((self.cr >> 4) & 3) + 1;
        if pos.is_multiple_of(pairs as u16) {
            let side = usize::from(pos / pairs as u16 % 2);
            self.high = side == 0;
            for pair in 0..pairs as usize {
                let mic = 2 * pair + side;
                let h = &mut self.history[mic];
                *h = (*h << 1) | u16::from(self.levels >> pair & 1);
                let delay = self.latched_delay >> (4 * mic) & 7;
                let byte = ((*h >> delay) & 255) as u64;
                let shift = 8 * (2 * pairs as usize - 1 - mic);
                self.next = (self.next & !(255 << shift)) | (byte << shift);
            }
        }
        let result = self.frame & (1 << (length - 1 - pos)) != 0;
        if pos + 1 == length {
            self.frame = self.next;
            self.latched_delay = self.delay;
        }
        result
    }
}
impl Sai {
    pub fn pdm_input(&mut self, levels: u8) {
        self.pdm.levels = levels;
    }

    pub fn valid(&self) -> bool {
        self.blocks.iter().all(|b| {
            b.bit < b.length()
                && b.frame < 192
                && b.fifo.len() <= 8
                && b.port.as_ref().is_none_or(AudioPort::valid)
                && (b.cfg[0] & EN == 0 || b.check().is_ok())
        })
    }
    pub fn irq(&self) -> bool {
        self.blocks.iter().any(|b| b.cfg[4] & b.status() != 0)
    }
    pub fn dma(&self, index: usize) -> bool {
        let b = &self.blocks[index];
        b.cfg[0] & (1 << 17) != 0 && b.status() & 8 != 0
    }
    pub fn port(&mut self, index: usize) -> &mut AudioPort {
        self.blocks[index].port.get_or_insert_with(Default::default)
    }
    pub fn write(&mut self, off: u32, v: u32, lanes: u32) -> Result<(), &'static str> {
        match off {
            0 => {
                let m = lanes & 0x33;
                self.global = self.global & !m | v & m;
                Ok(())
            }
            4..=67 => self.blocks[((off - 4) / 32) as usize].write(
                ((off - 4) % 32 / 4) as usize,
                v,
                lanes,
            ),
            68 => {
                let mask = lanes & 0xf31;
                let cr = self.pdm.cr & !mask | v & mask;
                if cr & 0xc00 != 0 || cr & 0x30 == 0x30 {
                    return Err("SAI PDM requires D1–D3 and CK1–CK2");
                }
                if self.blocks[0].cfg[0] & EN == 0 {
                    self.pdm.cr = cr;
                }
                Ok(())
            }
            72 => {
                let mask = lanes & 0x777777;
                self.pdm.delay = self.pdm.delay & !mask | v & mask;
                if self.blocks[0].cfg[0] & EN == 0 {
                    self.pdm.latched_delay = self.pdm.delay;
                }
                Ok(())
            }
            _ => Err("unsupported SAI register"),
        }
    }
    pub fn read(&mut self, off: u32) -> u32 {
        match off {
            0 => self.global,
            68 => self.pdm.cr,
            72 => self.pdm.delay,
            4..=67 => self.blocks[((off - 4) / 32) as usize].read(((off - 4) % 32 / 4) as usize),
            _ => 0,
        }
    }
    pub fn clock(&mut self, index: usize, sd: bool, now: Tick) -> Pins {
        let b = &mut self.blocks[index];
        if b.cfg[0] & EN == 0 {
            return Pins::default();
        }
        if b.protocol() == 1 {
            b.spdif()
        } else {
            let input = if index == 0 && self.pdm.cr & 1 != 0 && b.length() <= 64 {
                self.pdm.bit(b.bit, b.length())
            } else {
                sd
            };
            b.shift(input, now);
        }
        b.bit += 1;
        if b.bit == b.length() {
            b.bit = 0;
            b.frame = (b.frame + 1) % 192;
            if b.rx() {
                let limit = (b.cfg[1] >> 7 & 63) as u8;
                if b.nonzero {
                    b.silent = 0;
                } else if b.silent < limit {
                    b.silent += 1;
                    if b.silent == limit {
                        b.flags |= 2;
                    }
                }
                b.nonzero = false;
            }
            if b.stop {
                b.cfg[0] &= !EN;
                b.stop = false;
                b.silent = 0;
            }
        }
        b.pins
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Divider {
    route: pads::Route,
    scale: u16,
    ratio: (u64, u64),
    h7: bool,
    phase: u128,
    due: Option<Tick>,
}
/// No scheduled tick. The alternate function supplies each kernel cycle.
pub const EXTERNAL_CLOCK: (u64, u64) = (0, 1);

impl Divider {
    fn factors(&mut self, b: &Block) -> (u32, u128) {
        let c = b.cfg[0];
        let div = (c >> 20) & if self.h7 { 63 } else { 15 };
        let mclk = c & (1 << 19) == 0 && b.protocol() == 0;
        let prescale = if self.h7 {
            div.max(1)
        } else if mclk {
            (div * 2).max(1)
        } else {
            1
        };
        let scale = if mclk {
            (256 << ((c >> 26) & 1)) / u32::from(b.length())
        } else {
            1
        };
        self.scale = scale.max(1) as u16;
        let scale = if self.route.mclk() { 1 } else { scale.max(1) };
        (
            prescale * scale,
            1 << u32::from(self.route.observed() && b.protocol() != 1),
        )
    }

    fn schedule(&mut self, b: &Block, t: Tick) {
        let (num, den) = self.ratio;
        let c = b.cfg[0];
        if num == 0 || den == 0 || t.0 == u64::MAX || c & (EN | 2 | 3072) != EN {
            self.due = None;
            return;
        }
        if self.due.is_some() {
            return;
        }
        let (factor, edges) = self.factors(b);
        let period = u128::from(num) * u128::from(factor);
        let den = u128::from(den) * edges;
        let ticks = period.saturating_sub(self.phase).div_ceil(den);
        self.phase = self.phase + ticks * den - period;
        self.due = Some(Tick(
            t.0.saturating_add(u64::try_from(ticks).unwrap_or(u64::MAX)),
        ));
    }
}

/// Shared clock fanout. A synchronous block never owns a periodic event.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Fabric {
    devices: [Option<Box<Sai>>; 4],
    clocks: [[Divider; 2]; 4],
    enabled: [bool; 4],
}
impl Fabric {
    pub fn pdm_input(&mut self, i: usize, levels: u8) {
        self.devices[i]
            .get_or_insert_with(Default::default)
            .pdm_input(levels);
    }

    pub fn valid(&self, count: usize) -> bool {
        self.devices.iter().enumerate().all(|(i, d)| {
            d.as_ref().is_none_or(|s| i < count && s.valid())
                && self.clocks[i].iter().all(|c| {
                    c.phase
                        < if c.ratio.0 == 0 {
                            63 * 512
                        } else {
                            2 * u128::from(c.ratio.1.max(1))
                        }
                        && (c.due.is_none()
                            || self.enabled[i] && d.is_some() && c.ratio.0 > 0 && c.ratio.1 > 0)
                })
        })
    }
    pub fn gate(&mut self, i: usize, enabled: bool) {
        self.enabled[i] = enabled;
        if !enabled {
            for c in &mut self.clocks[i] {
                c.due = None;
            }
        }
    }
    /// Resets one SAI and releases its pins.
    pub fn reset<P: GpioPortInstance>(&mut self, i: usize, gpio: &mut [GpioPort<P>]) {
        self.release(i, gpio);
        self.clear(i);
    }

    fn clear(&mut self, i: usize) {
        if let Some(s) = &mut self.devices[i] {
            let ports = s.blocks.each_mut().map(|b| b.port.take());
            if ports.iter().all(Option::is_none) {
                self.devices[i] = None;
            } else {
                **s = Sai::default();
                for (b, p) in s.blocks.iter_mut().zip(ports) {
                    b.port = p;
                    if let Some(p) = &mut b.port {
                        p.refresh(|_, _| false);
                    }
                }
            }
        }
        self.clocks[i] = Default::default();
        self.enabled[i] = false;
    }
    pub fn kernel(&mut self, i: usize, j: usize, ratio: (u64, u64), h7: bool, now: Tick) {
        let c = &mut self.clocks[i][j];
        if c.ratio != ratio || c.h7 != h7 {
            // While the mux is gated, retain elapsed divider units. A
            // scheduled clock instead carries rounding past the next edge.
            let credit = if c.ratio.0 == 0 {
                c.phase
            } else if let Some(due) = c.due
                && let Some(s) = &self.devices[i]
            {
                let (factor, edges) = c.factors(&s.blocks[j]);
                let remaining = (u128::from(due.0.saturating_sub(now.0)) * u128::from(c.ratio.1))
                    .saturating_mul(edges)
                    .saturating_sub(c.phase)
                    .div_ceil(u128::from(c.ratio.0));
                u128::from(factor).saturating_sub(remaining)
            } else {
                0
            };
            c.phase = credit * u128::from(ratio.0.max(1));
            c.ratio = ratio;
            c.h7 = h7;
            c.due = None;
        }
        if self.enabled[i]
            && let Some(s) = &self.devices[i]
        {
            c.schedule(&s.blocks[j], now);
        }
    }
    pub fn irq(&self, i: usize) -> bool {
        self.enabled[i] && self.devices[i].as_ref().is_some_and(|s| s.irq())
    }
    pub fn dma(&self, i: usize, j: usize, tx: bool) -> bool {
        self.enabled[i]
            && self.devices[i]
                .as_ref()
                .is_some_and(|s| s.blocks[j].rx() != tx && s.dma(j))
    }
    /// Levels of the FS lines, two bits for each SAI with block A first.
    pub fn frame_syncs(&self) -> u8 {
        self.devices.iter().enumerate().fold(0, |levels, (i, dev)| {
            let Some(s) = dev.as_ref().filter(|_| self.enabled[i]) else {
                return levels;
            };
            s.blocks.iter().enumerate().fold(levels, |levels, (j, b)| {
                let high = b.cfg[0] & EN != 0 && b.protocol() != 1 && b.pins.fs;
                levels | u8::from(high) << (2 * i + j)
            })
        })
    }
    pub fn attached(&self, id: u8) -> Option<&AudioPort> {
        let n = usize::from(id.checked_sub(1)?);
        self.devices.get(n / 2)?.as_ref()?.blocks[n % 2]
            .port
            .as_ref()
    }

    pub fn reset_all(&mut self) {
        for i in 0..self.devices.len() {
            self.clear(i);
        }
    }

    pub fn port(&mut self, i: usize, j: usize) -> &mut AudioPort {
        self.devices[i].get_or_insert_with(Default::default).port(j)
    }
    pub fn next_event(&self) -> Option<Tick> {
        self.clocks.iter().flatten().filter_map(|c| c.due).min()
    }
    pub fn write(
        &mut self,
        i: usize,
        o: u32,
        v: u32,
        lanes: u32,
        t: Tick,
    ) -> Result<(), &'static str> {
        if !self.enabled[i] {
            return Ok(());
        }
        if matches!(o, 68 | 72) && (!self.clocks[i][0].h7 || !matches!(i, 0 | 3)) {
            return Err("PDM unavailable on this SAI instance");
        }
        let s = self.devices[i].get_or_insert_with(Default::default);
        s.write(o, v, lanes)?;
        let b = &mut s.blocks[0];
        if s.pdm.cr & 1 != 0
            && b.cfg[0] & EN != 0
            && (b.cfg[0] & 15 != 1 || b.length() != 16 * ((s.pdm.cr >> 4 & 3) as u16 + 1))
        {
            b.cfg[0] &= !EN;
            return Err("SAI PDM frame configuration");
        }
        for (c, b) in self.clocks[i].iter_mut().zip(&s.blocks) {
            if b.cfg[0] & EN == 0 && c.ratio.0 == 0 {
                c.phase = 0;
            }
            c.schedule(b, t);
        }
        Ok(())
    }
    pub fn read(&mut self, i: usize, o: u32) -> u32 {
        if !self.enabled[i] {
            return 0;
        }
        self.devices[i].get_or_insert_with(Default::default).read(o)
    }
    pub fn strobe(&mut self, i: usize, j: usize, sd: bool, t: Tick) -> Pins {
        if !self.enabled[i] {
            return Pins::default();
        }
        let Some(source) = self.devices[i].as_mut() else {
            return Pins::default();
        };
        let pins = source.clock(j, sd, t);
        let exported = (source.global >> 4) == j as u32 + 1;
        if source.blocks[j ^ 1].cfg[0] >> 10 & 3 == 1 {
            source.clock(j ^ 1, self.clocks[i][j ^ 1].route.sd, t);
        }
        if exported {
            for (k, dev) in self.devices.iter_mut().enumerate() {
                if k == i || !self.enabled[k] {
                    continue;
                }
                let Some(s) = dev else { continue };
                if s.global & 3 != i as u32 {
                    continue;
                }
                for a in 0..2 {
                    if s.blocks[a].cfg[0] >> 10 & 3 == 2 {
                        s.clock(a, self.clocks[k][a].route.sd, t);
                        if s.blocks[a ^ 1].cfg[0] >> 10 & 3 == 1 {
                            s.clock(a ^ 1, self.clocks[k][a ^ 1].route.sd, t);
                        }
                    }
                }
            }
        }
        pins
    }
    pub fn sync(&mut self, now: Tick) {
        while let Some(t) = self.next_event().filter(|t| *t <= now) {
            for i in 0..4 {
                for j in 0..2 {
                    if self.clocks[i][j].due != Some(t) {
                        continue;
                    }
                    let c = &mut self.clocks[i][j];
                    if let Some(d) = &self.devices[i]
                        && c.route.edge(&d.blocks[j], c.scale)
                    {
                        let sd = c.route.sd;
                        self.strobe(i, j, sd, t);
                    }
                    let c = &mut self.clocks[i][j];
                    c.due = None;
                    if let Some(d) = &self.devices[i] {
                        c.schedule(&d.blocks[j], t);
                    }
                }
            }
        }
    }
}
