//! RM0433 §23, indirect SDR transfers and memory-mapped reads.
use mimop::time::Tick;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub trait Wire {
    fn select(&mut self, on: bool);
    fn shift(&mut self, bits: u32, count: u8, lanes: u8) -> u32;
}
pub mod reg {
    pub const CR: u32 = 0;
    pub const DCR: u32 = 4;
    pub const SR: u32 = 8;
    pub const FCR: u32 = 12;
    pub const DLR: u32 = 16;
    pub const CCR: u32 = 20;
    pub const AR: u32 = 24;
    pub const ABR: u32 = 28;
    pub const DR: u32 = 32;
    pub const PSMKR: u32 = 36;
    pub const PSMAR: u32 = 40;
    pub const PIR: u32 = 44;
    pub const LPTR: u32 = 48;
}
use reg::*;
const MASKS: [u32; 13] = [
    0xffdf1fdf, 0x1f0701, 0, 0, !0, 0xff7fffff, !0, !0, 0, !0, !0, 65535, 65535,
];
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct QuadSpi {
    #[serde(skip)]
    unsupported: Option<&'static str>,
    regs: [u32; 13],
    flags: u32,
    fifo: VecDeque<u8>,
    left: u64,
    active: bool,
    selected: bool,
    now: Tick,
    clock: Option<(u64, u64)>,
    // Remaining kernel cycles in units of 1/scale, including CSHT while idle.
    scale: u64,
    delay: u128,
}
fn lanes(mode: u32) -> u8 {
    [0, 1, 2, 4][(mode & 3) as usize]
}
impl QuadSpi {
    pub fn unsupported(&self) -> Option<&'static str> {
        self.unsupported
    }
    fn reg(&self, a: u32) -> u32 {
        self.regs[(a / 4) as usize]
    }
    fn ccr(&self) -> u32 {
        self.reg(CCR)
    }
    fn reading(&self) -> bool {
        self.ccr() & 1 << 26 != 0
    }
    fn data_lanes(&self) -> u8 {
        lanes(self.ccr() >> 24)
    }
    fn writing(&self) -> bool {
        !self.reading() && self.data_lanes() != 0
    }
    fn busy(&self) -> bool {
        self.active || !self.fifo.is_empty()
    }
    fn size(&self) -> u64 {
        2u64 << (self.reg(DCR) >> 16)
    }
    pub fn status(&self) -> u32 {
        let n = self.fifo.len() as u32;
        let threshold = (self.reg(CR) >> 8 & 31) + 1;
        let ft = if self.reading() {
            n >= threshold || !self.active && n != 0
        } else {
            self.ccr() != 0 && 32 - n >= threshold
        };
        self.flags | (ft as u32) << 2 | (self.busy() as u32) << 5 | n << 8
    }
    pub fn irq(&self) -> bool {
        self.status() & (self.reg(CR) >> 16) & 31 != 0
    }
    pub fn bank_two(&self) -> bool {
        self.reg(CR) & 128 != 0
    }
    pub fn kernel_ratio(&self) -> Option<(u64, u64)> {
        self.clock
    }
    pub fn set_kernel_ratio(&mut self, ratio: Option<(u64, u64)>) {
        if let Some((n, d)) = ratio {
            assert!(n != 0 && d != 0);
            if self.scale != 0 && n != self.scale {
                let old = self.scale as u128;
                self.delay =
                    self.delay / old * n as u128 + ((self.delay % old) * n as u128).div_ceil(old);
            }
            self.scale = n;
        }
        self.clock = ratio;
    }
    fn clocks(&self, n: u32) -> u128 {
        n as u128 * ((self.reg(CR) >> 24) + 1) as u128 * self.scale as u128
    }
    pub fn next_event(&self) -> Option<Tick> {
        let (_, d) = self.clock?;
        if !self.active || self.delay == 0 {
            return None;
        }
        self.now
            .0
            .checked_add(self.delay.div_ceil(d as u128).try_into().ok()?)
            .map(Tick)
    }
    // The header and first byte share one deadline.
    fn begin(&mut self, w: &mut impl Wire) {
        self.selected = true;
        let cycles = self.header(w, self.reg(AR));
        self.delay = self.clocks(cycles);
    }
    fn header(&self, w: &mut impl Wire, address: u32) -> u32 {
        w.select(true);
        let c = self.ccr();
        let mut cycles = 1;
        for (mode, bits, count) in [
            (c >> 8, c & 255, 8),
            (c >> 10, address, 8 * ((c >> 12 & 3) + 1) as u8),
        ] {
            let width = lanes(mode);
            if width != 0 {
                w.shift(bits & (!0u32 >> (32 - count)), count, width);
                cycles += (count / width) as u32;
            }
        }
        let dummy = (c >> 18) & 31;
        let width = self.data_lanes().max(1);
        if dummy != 0 {
            w.shift(0, dummy as u8 * width, width);
        }
        cycles
            + dummy
            + if self.data_lanes() != 0 {
                8 / width as u32
            } else {
                0
            }
    }
    /// RM0433 §23.3.7. Each bus read issues a complete SDR transaction.
    pub fn mapped_read(&self, w: &mut impl Wire, address: u32, n: usize) -> Option<u64> {
        if self.reg(CR) & 1 == 0
            || self.clock.is_none()
            || self.ccr() >> 26 & 3 != 3
            || !(1..=8).contains(&n)
            || u64::from(address) + n as u64 > self.size().min(1 << 28)
            || self.data_lanes() == 0
            || self.busy()
        {
            return None;
        }
        self.header(w, address);
        let mut bytes = [0u8; 8];
        for byte in &mut bytes[..n] {
            *byte = w.shift(0, 8, self.data_lanes()) as u8;
        }
        w.select(false);
        Some(u64::from_le_bytes(bytes))
    }
    fn length(&self) -> Option<u64> {
        let addr = if self.ccr() & 0xc00 != 0 {
            self.reg(AR) as u64
        } else {
            0
        };
        let len = self.reg(DLR);
        let size = self.size();
        let left = if self.data_lanes() == 0 {
            0
        } else if len == u32::MAX {
            if size == 1 << 32 {
                u64::MAX
            } else {
                size.saturating_sub(addr)
            }
        } else {
            len as u64 + 1
        };
        (addr < size && (left == u64::MAX || addr + left <= size)).then_some(left)
    }
    fn start(&mut self, w: &mut impl Wire) {
        let Some(left) = self.length() else {
            self.flags |= 1;
            return;
        };
        self.scale = self.scale.max(1);
        self.active = true;
        self.left = left;
        // Without a kernel clock nothing reaches the flash. One unit keeps the start pending.
        if self.clock.is_none() {
            self.delay = self.delay.max(1);
        }
        if self.delay == 0 {
            self.begin(w)
        }
    }
    fn end(&mut self, w: &mut impl Wire) {
        if self.selected {
            w.select(false);
            self.delay = self.clocks((self.reg(DCR) >> 8 & 7) + 1);
        }
        self.selected = false;
        self.active = false;
        self.left = 0;
    }
    pub fn sync(&mut self, now: Tick, w: &mut impl Wire) {
        let elapsed = now.0 - self.now.0;
        self.now = now;
        let Some((_, d)) = self.clock else { return };
        let mut budget = elapsed as u128 * d as u128;
        while self.active && self.delay != 0 && budget >= self.delay {
            budget -= self.delay;
            self.delay = 0;
            if !self.selected {
                self.begin(w);
                continue;
            }
            if self.left != 0 {
                let width = self.data_lanes();
                if self.reading() {
                    self.fifo.push_back(w.shift(0, 8, width) as u8);
                } else {
                    w.shift(self.fifo.pop_front().unwrap().into(), 8, width);
                }
                if self.left != u64::MAX {
                    self.left -= 1
                }
                if self.left != 0 {
                    let paused = if self.reading() {
                        self.fifo.len() == 32
                    } else {
                        self.fifo.is_empty()
                    };
                    if !paused {
                        self.delay = self.clocks(8 / width as u32)
                    }
                    continue;
                }
            }
            self.end(w);
            self.flags |= 2;
        }
        self.delay = self.delay.saturating_sub(budget);
    }
    pub fn read(&mut self, a: u32, n: usize) -> u32 {
        self.unsupported = None;
        match a {
            SR => self.status(),
            DR => {
                // RM0433 §23.5.9. A read waits only until the transfer completes.
                if self.active && (!self.reading() || self.fifo.len() < n) {
                    self.unsupported = Some("DR read would stall");
                    return 0;
                }
                let mut v = 0;
                for i in 0..n {
                    v |= u32::from(self.fifo.pop_front().unwrap_or(0)) << (8 * i)
                }
                if self.active && self.delay == 0 && self.fifo.len() <= 28 {
                    self.delay = self.clocks(8 / self.data_lanes() as u32)
                }
                v
            }
            _ => self.reg(a),
        }
    }
    pub fn write(&mut self, a: u32, v: u32, n: usize, w: &mut impl Wire) {
        let i = (a / 4) as usize;
        let value = v & MASKS[i];
        if self.busy()
            && (matches!(a, CCR | AR | DCR | DLR)
                || a == CR && (value ^ self.reg(CR)) & !0x1f1f03 != 0)
        {
            self.unsupported = Some("configuration while BUSY");
            return;
        }
        self.unsupported = match a {
            CR if value & 4 != 0 => Some("DMAEN"),
            CR if value & 8 != 0 => Some("TCEN"),
            CR if value & 64 != 0 => Some("DFM"),
            CCR if value >> 26 & 3 == 2 => Some("FMODE auto-polling"),
            CCR if value >> 26 & 3 == 3 && (value & 0xc00 == 0 || lanes(value >> 24) == 0) => {
                Some("memory-mapped mode requires address and data")
            }
            CCR if value & 1 << 31 != 0 => Some("DDRM"),
            CCR if value & 1 << 29 != 0 => Some("FRCM"),
            CCR if value & 1 << 28 != 0 => Some("SIOO"),
            CCR if value & 0xc000 != 0 => Some("ABMODE"),
            _ => None,
        };
        if self.unsupported.is_some() {
            return;
        }
        self.regs[i] = value;
        if a == FCR {
            self.flags &= !(v & 0x1b)
        }
        if a == CR && value & 3 != 1 {
            self.end(w);
            self.fifo.clear();
            self.flags |= value & 2;
            self.regs[i] &= !2;
        }
        if self.reg(CR) & 1 == 0 {
            return;
        }
        if self.ccr() >> 26 & 3 == 3 {
            return;
        }
        let address = self.ccr() & 0xc00 != 0;
        match a {
            AR if v as u64 >= self.size() => self.flags |= 1,
            CCR | AR if address == (a == AR) && !self.writing() && self.ccr() != 0 => self.start(w),
            DR if self.writing() => {
                if self.fifo.len() + n > 32 {
                    self.unsupported = Some("DR write would stall");
                    return;
                }
                if !self.active {
                    self.start(w)
                }
                if self.active {
                    let room = self.left.saturating_sub(self.fifo.len() as u64);
                    self.fifo.extend(&v.to_le_bytes()[..n.min(room as usize)]);
                    if self.delay == 0 {
                        self.delay = self.clocks(8 / self.data_lanes() as u32)
                    }
                }
            }
            _ => (),
        }
    }
    fn valid_transfer(&self) -> bool {
        let level = self.fifo.len() as u64;
        if !self.busy() {
            return !self.selected && self.left == 0;
        }
        let Some(length) = self.length() else {
            return false;
        };
        if self.reg(CR) & 1 == 0
            || self.scale == 0
            || self.ccr() == 0
            || level > 32
            || self.left > length
        {
            return false;
        }
        if !self.active {
            return !self.selected && self.reading() && self.left == 0 && level <= length;
        }
        if !self.selected && (self.delay == 0 || self.left != length) {
            return false;
        }
        if self.data_lanes() == 0 {
            return level == 0 && self.delay != 0;
        }
        if self.left == 0 || length == u64::MAX && self.left != length {
            return false;
        }
        if self.reading() {
            (length == u64::MAX || level <= length - self.left)
                && if self.delay == 0 {
                    level > 28
                } else {
                    level < 32
                }
        } else {
            level <= self.left && (level == 0) == (self.delay == 0)
        }
    }
    pub fn valid_saved_state(&self, now: Tick) -> bool {
        self.now <= now
            && self.regs.iter().zip(MASKS).all(|(v, m)| v & !m == 0)
            && self.reg(CR) & 0x4e == 0
            && self.ccr() & 0xb000c000 == 0
            && self.ccr() >> 26 & 3 != 2
            && self.flags & !3 == 0
            && self
                .clock
                .is_none_or(|(n, d)| n != 0 && d != 0 && n == self.scale)
            && self.delay <= self.scale as u128 * 256 * 80
            && self.next_event().is_none_or(|t| t > now)
            && self.valid_transfer()
    }
}
