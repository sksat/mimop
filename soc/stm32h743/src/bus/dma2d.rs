//! RM0433 §18. Advance the pixel pipeline only at virtual bus deadlines.
use super::{Stm32h743Bus, Tick, m};
use mimop_stm32_common::ip::merge;
use serde::{Deserialize, Serialize};

pub(super) const GATE: (u32, u32) = (crate::rcc::registers::AHB3ENR, 4);
const MASK: [u32; 20] = [
    0x73f47, 0, 0, !0, 65535, !0, 65535, 0xff3fff3f, 0xffffff, 0xff33ff3f, 0xffffff, !0, !0,
    0x300107, !0, !0, 65535, 0x3fffffff, 65535, 0xff01,
];
const BITS: [u32; 12] = [32, 24, 16, 16, 16, 8, 8, 16, 4, 8, 4, 8];
const START: u32 = 1;
const SUSP: u32 = 2;
const ABORT: u32 = 4;
const CLUT: u32 = 32;
const TE: u32 = 1;
const TC: u32 = 2;
const TW: u32 = 4;
const CAE: u32 = 8;
const CTC: u32 = 16;
const CE: u32 = 32;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Engine {
    r: [u32; 20],
    palette: Vec<u32>,
    x: u32,
    y: u32,
    pub(super) due: Option<Tick>,
}
impl Default for Engine {
    fn default() -> Self {
        Self {
            r: [0; 20],
            palette: vec![0; 512],
            x: 0,
            y: 0,
            due: None,
        }
    }
}
fn swap(mut v: u32, cfg: u32) -> u32 {
    if cfg & (1 << 20) != 0 {
        v ^= 0xff000000;
    }
    if cfg & (1 << 21) != 0 {
        v = (v & 0xff00ff00) | ((v & 255) << 16) | ((v >> 16) & 255);
    }
    v
}
fn expand(v: u32, n: u32) -> u32 {
    let x = (v & ((1 << n) - 1)) << (8 - n);
    x | (x >> n)
}
fn unpack(v: u32, cm: usize) -> u32 {
    match cm {
        1 => v | 0xff000000,
        2 => 0xff000000 | expand(v >> 11, 5) << 16 | expand(v >> 5, 6) << 8 | expand(v, 5),
        3 => {
            ((v >> 15) * 0xff000000)
                | expand(v >> 10, 5) << 16
                | expand(v >> 5, 5) << 8
                | expand(v, 5)
        }
        4 => {
            expand(v >> 12, 4) << 24
                | expand(v >> 8, 4) << 16
                | expand(v >> 4, 4) << 8
                | expand(v, 4)
        }
        _ => v,
    }
}
fn pack(v: u32, cm: usize) -> u32 {
    match cm {
        2 => (v >> 8 & 0xf800) | (v >> 5 & 0x7e0) | (v >> 3 & 31),
        3 => (v >> 16 & 0x8000) | (v >> 9 & 0x7c00) | (v >> 6 & 0x3e0) | (v >> 3 & 31),
        4 => (v >> 16 & 0xf000) | (v >> 12 & 0xf00) | (v >> 8 & 0xf0) | (v >> 4 & 15),
        _ => v,
    }
}
fn blend(f: u32, b: u32) -> u32 {
    let af = f >> 24;
    let ab = b >> 24;
    let weight = ab - af * ab / 255;
    let a = af + weight;
    if a == 0 {
        return 0;
    }
    [0, 8, 16].into_iter().fold(a << 24, |out, shift| {
        let color = ((f >> shift & 255) * af + (b >> shift & 255) * weight) / a;
        out | color << shift
    })
}
fn load(bus: &mut Stm32h743Bus, a: u32, n: u32) -> Option<u32> {
    if a >> 28 == 9 {
        return bus.mapped_qspi(a, n as usize).map(|v| v as u32);
    }
    let (i, pos) = m::window(a, n)?;
    if !(matches!(i, 3 | 4) || i == 0 && bus.flash_if.readable(pos, n as usize)) {
        return None;
    }
    let mut bytes = [0; 4];
    bytes[..n as usize].copy_from_slice(&bus.memory[i][pos..pos + n as usize]);
    Some(u32::from_le_bytes(bytes))
}
impl Engine {
    pub(super) fn irq(&self) -> bool {
        self.r[1] & (self.r[0] >> 8) != 0
    }
    pub(super) fn flags(&self) -> u32 {
        self.r[1]
    }
    fn loading(&self) -> Option<usize> {
        [0, 1].into_iter().find(|&i| self.r[7 + 2 * i] & CLUT != 0)
    }
    fn busy(&self) -> bool {
        self.r[0] & START != 0 || self.loading().is_some()
    }
    fn width(&self) -> u32 {
        self.r[17] >> 16
    }
    fn mode(&self) -> u32 {
        self.r[0] >> 16
    }
    fn format(&self, i: usize) -> usize {
        (self.r[7 + 2 * i] & 15) as usize
    }
    fn offset(&self, i: usize, bits: u32) -> u32 {
        let n = self.r[[4, 6, 16][i]];
        if self.r[0] & 64 == 0 { n * bits / 8 } else { n }
    }
    fn address(&self, i: usize, bits: u32) -> u32 {
        let stride = self.width() * bits / 8 + self.offset(i, bits);
        self.r[[3, 5, 15][i]]
            .wrapping_add(stride.wrapping_mul(self.y))
            .wrapping_add(self.x * bits / 8)
    }
    fn configuration(&self) -> bool {
        if let Some(i) = self.loading() {
            return self.format(i) != 11
                && (self.r[7 + 2 * i] & 16 != 0 || self.r[11 + i] & 3 == 0);
        }
        let mode = self.mode();
        if mode > 5 || self.width() == 0 || self.r[17] & 65535 == 0 {
            return false;
        }
        for i in 0..2 {
            if (i == 0 && matches!(mode, 3 | 4)) || (i == 1 && !matches!(mode, 2 | 4 | 5)) {
                continue;
            }
            let cm = self.format(i);
            if cm > 11 - i || self.r[7 + i * 2] >> 16 & 3 == 3 {
                return false;
            }
            let bits = BITS[cm];
            if bits == 4
                && (self.width() & 1 != 0 || self.r[0] & 64 == 0 && self.r[4 + i * 2] & 1 != 0)
            {
                return false;
            }
            if !self.r[3 + 2 * i].is_multiple_of(match bits {
                32 => 4,
                16 => 2,
                _ => 1,
            }) {
                return false;
            }
            if cm == 11 {
                let css = self.r[7] >> 18 & 3;
                if mode == 0
                    || css == 3
                    || !(self.width() + self.r[4]).is_multiple_of(if css == 0 { 8 } else { 16 })
                {
                    return false;
                }
            }
        }
        let out = if mode == 0 {
            self.format(0)
        } else {
            (self.r[13] & 7) as usize
        };
        if mode != 0
            && (out > 4
                || !self.r[15].is_multiple_of(match out {
                    0 => 4,
                    2..=4 => 2,
                    _ => 1,
                }))
        {
            return false;
        }
        self.r[13] & 256 == 0 || (self.width() | self.r[15] | self.offset(2, BITS[out])) & 1 == 0
    }
    pub(super) fn valid(&self) -> bool {
        self.palette.len() == 512
            && self.r[1] & !63 == 0
            && self
                .r
                .iter()
                .zip(MASK)
                .enumerate()
                .all(|(i, (&v, m))| i == 1 || v & !m == 0)
            && (!self.busy()
                || self.configuration()
                    && if self.loading().is_some() {
                        self.x < 256
                    } else {
                        self.x < self.width() && self.y < self.r[17] & 65535
                    })
    }
    fn finish(&mut self, flag: u32) {
        self.r[1] |= flag;
        self.r[0] &= !7;
        self.r[7] &= !CLUT;
        self.r[9] &= !CLUT;
        self.due = None;
    }
    fn schedule(&mut self, now: Tick) {
        self.due = if self.busy() && self.r[0] & SUSP == 0 {
            let delay = if self.r[19] & 1 != 0 {
                self.r[19] >> 8
            } else {
                0
            };
            Some(Tick(now.0.saturating_add(1 + u64::from(delay))))
        } else {
            None
        };
    }
    pub(super) fn access(&mut self, offset: u32, write: Option<(u32, u32)>, now: Tick) -> u32 {
        if offset >= 1024 {
            if self.busy() {
                self.r[1] |= CAE;
                return 0;
            }
            let v = &mut self.palette[((offset - 1024) / 4) as usize];
            if let Some((data, lanes)) = write {
                *v = merge(*v, data, lanes, !0);
            }
            return *v;
        }
        let i = (offset / 4) as usize;
        let Some((v, lanes)) = write else {
            return self.r[i];
        };
        if i == 2 {
            self.r[1] &= !(v & lanes);
            return 0;
        }
        let busy = self.busy();
        let mask = match i {
            0 if busy => 0x3f06,
            19 => MASK[i],
            _ if busy => 0,
            _ => MASK[i],
        };
        self.r[i] = merge(self.r[i], v, lanes, mask);
        if self.r[0] & ABORT != 0 {
            self.finish(0);
        } else if !busy && self.busy() {
            self.x = 0;
            self.y = 0;
            if !self.configuration() {
                self.finish(CE);
            } else {
                self.schedule(now);
            }
        } else if i == 0 {
            if !busy {
                self.r[0] &= !SUSP;
            }
            if self.r[0] & SUSP != 0 || self.due.is_none() {
                self.schedule(now);
            }
        }
        0
    }
    fn ycbcr(&self, bus: &mut Stm32h743Bus) -> Option<u32> {
        let css = self.r[7] >> 18 & 3;
        let w = if css == 0 { 1 } else { 2 };
        let h = if css == 2 { 2 } else { 1 };
        let row = (self.width() + self.r[4]) / (8 * w);
        let index = (self.y / (8 * h)) * row + self.x / (8 * w);
        let base = self.r[3].wrapping_add(index.wrapping_mul(64 * (w * h + 2)));
        let mut sample =
            |block, offset| load(bus, base.wrapping_add(64 * block + offset), 1).map(|v| v as i32);
        let y = sample(
            (self.y / 8 % h) * w + self.x / 8 % w,
            self.y % 8 * 8 + self.x % 8,
        )?;
        let chroma = self.y / h % 8 * 8 + self.x / w % 8;
        let cb = sample(w * h, chroma)? - 128;
        let cr = sample(w * h + 1, chroma)? - 128;
        let component = |delta: i32| (y + ((delta + 32768) >> 16)).clamp(0, 255) as u32;
        Some(
            0xff000000
                | component(91881 * cr) << 16
                | component(-22554 * cb - 46802 * cr) << 8
                | component(116130 * cb),
        )
    }
    fn input(&self, bus: &mut Stm32h743Bus, i: usize) -> Option<u32> {
        let cfg = self.r[7 + 2 * i];
        let cm = self.format(i);
        let color = self.r[8 + 2 * i];
        let mut pixel = if self.mode() == 4 + i as u32 {
            0xff000000 | color
        } else if cm == 11 {
            self.ycbcr(bus)?
        } else {
            let bits = BITS[cm];
            let mut raw = load(bus, self.address(i, bits), bits.div_ceil(8))?;
            if bits == 4 {
                raw = raw >> (4 * (self.x & 1)) & 15;
            }
            match cm {
                5..=8 => {
                    let index = raw & if cm == 6 { 15 } else { 255 };
                    let entry = self.palette[256 * i + index as usize];
                    let alpha = match cm {
                        6 => expand(raw >> 4, 4),
                        7 => raw >> 8,
                        _ if cfg & 16 != 0 => 255,
                        _ => entry >> 24,
                    };
                    alpha << 24 | entry & 0xffffff
                }
                9 => raw << 24 | color,
                10 => expand(raw, 4) << 24 | color,
                _ => unpack(raw, cm),
            }
        };
        let a = match cfg >> 16 & 3 {
            1 => cfg >> 24,
            2 => (cfg >> 24) * (pixel >> 24) / 255,
            _ => pixel >> 24,
        };
        pixel = (pixel & 0xffffff) | (a << 24);
        Some(swap(pixel, cfg))
    }
    fn pixel(&self, bus: &mut Stm32h743Bus) -> Option<()> {
        let mode = self.mode();
        let cfg = self.r[13];
        let cm = if mode == 0 {
            self.format(0)
        } else {
            (cfg & 7) as usize
        };
        let bits = BITS[cm];
        let n = bits.div_ceil(8);
        let value = if mode == 0 {
            load(bus, self.address(0, bits), n)?
        } else {
            let pixel = match mode {
                1 => self.input(bus, 0)?,
                3 => unpack(self.r[14] & (!0u32 >> (32 - bits)), cm),
                _ => blend(self.input(bus, 0)?, self.input(bus, 1)?),
            };
            pack(swap(pixel, cfg), cm)
        };
        let addr = self.address(2, bits);
        for (k, &v) in value.to_le_bytes()[..n as usize].iter().enumerate() {
            let a = addr.wrapping_add(k as u32) ^ ((cfg >> 8) & 1);
            let (i @ (3 | 4), pos) = m::window(a, 1)? else {
                return None;
            };
            bus.memory[i][pos] = v;
        }
        Some(())
    }
    fn step(&mut self, bus: &mut Stm32h743Bus) -> Option<()> {
        if let Some(i) = self.loading() {
            let cfg = self.r[7 + 2 * i];
            let n = if cfg & 16 == 0 { 4 } else { 3 };
            let value = load(bus, self.r[11 + i].wrapping_add(self.x * n), n)?;
            self.palette[256 * i + self.x as usize] =
                if n == 3 { value | 0xff000000 } else { value };
            if self.x == (cfg >> 8 & 255) {
                self.finish(CTC);
            } else {
                self.x += 1;
            }
        } else {
            self.pixel(bus)?;
            self.x += if self.mode() == 0 && BITS[self.format(0)] == 4 {
                2
            } else {
                1
            };
            if self.x >= self.width() {
                self.x = 0;
                self.y += 1;
                if self.y == self.r[18] {
                    self.r[1] |= TW;
                }
                if self.y == self.r[17] & 65535 {
                    self.finish(TC);
                }
            }
        }
        Some(())
    }
}
impl Stm32h743Bus {
    pub(super) fn step_dma2d(&mut self) {
        let mut engine = self.dma2d.take().unwrap();
        let before = engine.flags();
        if engine.step(self).is_none() {
            engine.finish(TE);
        }
        engine.schedule(self.now);
        let raised = engine.flags() & !before;
        self.dma2d = Some(engine);
        self.deadline.set(None);
        if raised != 0 {
            self.lines_dirty = true;
            for (flag, id) in [(CTC, 24), (TC, 25), (TW, 26)] {
                if raised & flag != 0 {
                    self.mdma_request(id);
                }
            }
        }
    }
    pub(crate) fn dma2d_irq(&self) -> bool {
        self.dma2d.as_ref().is_some_and(|d| d.irq()) && self.rcc.link_enabled(GATE)
    }
    pub(super) fn dma2d_due(&self) -> Option<Tick> {
        self.dma2d
            .as_ref()?
            .due
            .filter(|_| self.rcc.link_enabled(GATE))
            .map(|t| t.max(self.now))
    }
}
