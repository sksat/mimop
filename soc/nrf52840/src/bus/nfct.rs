use super::{Bus, NFCT, Signal, V7mBus, register};
use crate::bus::Dma;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
pub(super) const MASK: u32 = 0x1c5cff;

fn ticks(carrier: u64) -> u64 {
    (carrier * 1600).div_ceil(339)
}

impl Bus {
    pub fn set_nfc_field(&mut self, present: bool) {
        let n = &mut self.nfct;
        if n.field == present {
            return;
        }
        n.field = present;
        if present && n.sense {
            n.signal.due = Some(self.now + 1280)
        }
        if !present && (n.sense || n.state != 0) {
            n.signal.raise(4);
            n.signal.due = None;
            n.selected = false;
            n.state = 0;
            n.sense |= n.shorts & 2 != 0;
        }
        self.finish_device(31, NFCT);
        self.propagate();
    }
    /// Inject data bits in wire order, including CRC-A. Parity and framing are implicit.
    pub fn inject_nfc(&mut self, data: &[u8], bits: usize) -> bool {
        let n = &mut self.nfct;
        if !n.field || n.state != 3 || bits == 0 || bits > 4095 || bits.div_ceil(8) != data.len() {
            return false;
        }
        n.frame = data.to_vec();
        n.bits = bits;
        n.state = 4;
        n.signal.raise(32);
        n.signal.due = Some(self.now + ticks(128 * (bits + bits / 8 + 2) as u64));
        self.finish_device(31, NFCT);
        self.propagate();
        true
    }
    pub fn take_nfc_frame(&mut self) -> Option<(Vec<u8>, usize)> {
        self.nfct.output.pop_front()
    }
    pub fn crc_a(data: &[u8]) -> [u8; 2] {
        let mut crc = 0x6363u16;
        for b in data {
            crc ^= u16::from(*b);
            for _ in 0..8 {
                crc = (crc >> 1) ^ if crc & 1 != 0 { 0x8408 } else { 0 }
            }
        }
        crc.to_le_bytes()
    }
}
#[derive(Serialize, Deserialize)]
pub(super) struct Tag {
    pub signal: Signal,
    pub field: bool,
    pub sense: bool,
    state: u32,
    sleep: bool,
    selected: bool,
    cascade: usize,
    rx: bool,
    shorts: u32,
    error: u32,
    status: u32,
    regs: [u32; 9],
    uid: [u32; 3],
    auto: u32,
    sens: u32,
    sel: u32,
    last: Option<u64>,
    phase: u64,
    frame: Vec<u8>,
    bits: usize,
    output: VecDeque<(Vec<u8>, usize)>,
}
impl Default for Tag {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            field: false,
            sense: false,
            state: 0,
            sleep: false,
            selected: false,
            cascade: 0,
            rx: false,
            shorts: 0,
            error: 0,
            status: 0,
            regs: [0x480, 4096, 1, 0, 0, 0x17, 0, 0x15, 0],
            uid: [0x6363, 0, 0],
            auto: 2,
            sens: 1,
            sel: 0,
            last: None,
            phase: 0,
            frame: vec![],
            bits: 0,
            output: VecDeque::new(),
        }
    }
}
impl Tag {
    pub fn valid(&self) -> bool {
        self.signal.valid(MASK)
            && self.cascade <= 2
            && self.sens >> 6 & 3 <= 2
            && self.bits <= 4111
            && self.bits.div_ceil(8) == self.frame.len()
            && self.regs[6] <= 4095
            && self.regs[4] <= 511
    }
    fn activate(&mut self, now: u64) {
        self.sense = false;
        self.state = 2;
        self.signal.due = Some(now + 32000)
    }
    fn receive(&mut self) {
        self.rx = true;
        self.signal.raise(1 << 20)
    }
    fn send(&mut self, now: u64, crc: bool) -> Option<()> {
        if crc {
            if !self.bits.is_multiple_of(8) {
                return None;
            }
            self.frame.extend(Bus::crc_a(&self.frame));
            self.bits += 16;
        }
        let start = if let Some(last) = self.last
            && self.regs[2] != 0
        {
            let max = last + ticks(self.phase + u64::from(self.regs[1]));
            let min = last + ticks(self.phase + u64::from(self.regs[0]));
            if now > max || min > max {
                self.error |= 1;
                self.signal.raise(128);
                return Some(());
            }
            match self.regs[2] {
                2 => max,
                3 => {
                    let elapsed = ((now - last).saturating_sub(1) * 339 / 1600
                        + u64::from(now > last))
                    .saturating_sub(self.phase);
                    let grid = elapsed.max(self.regs[0].into()).div_ceil(128) * 128;
                    if grid > u64::from(self.regs[1]) {
                        self.error |= 1;
                        self.signal.raise(128);
                        return Some(());
                    }
                    last + ticks(self.phase + grid)
                }
                _ => now.max(min),
            }
        } else {
            now
        };
        self.state = 5;
        self.signal.due = Some(start.max(now + 1));
        Some(())
    }
    fn resolve(&mut self, now: u64) -> Option<()> {
        let size = (self.sens >> 6 & 3) as usize;
        if self.bits == 7 && (self.frame[0] == 0x52 || self.frame[0] == 0x26 && !self.sleep) {
            self.sleep = false;
            self.selected = false;
            self.cascade = size;
            self.signal.raise(1 << 14);
            self.frame = (self.sens as u16).to_le_bytes().to_vec();
            self.bits = 16;
            return self.send(now, false);
        }
        if self.sleep {
            return Some(());
        }
        if self.frame.starts_with(&[0x50, 0])
            && self.bits == 32
            && Bus::crc_a(&self.frame) == [0, 0]
        {
            self.sleep = true;
            self.selected = false;
            self.error |= 1;
            self.signal.raise(128);
            return Some(());
        }
        let i = self.cascade;
        if i > size || self.frame.len() < 2 || usize::from(self.frame[0]) != 0x93 + 2 * (size - i) {
            self.signal.raise(1 << 18);
            return Some(());
        }
        let mut id = self.uid[i].to_be_bytes().to_vec();
        if i != 0 {
            id[0] = 0x88
        }
        id.push(id.iter().fold(0, |a, b| a ^ b));
        match self.frame[1] {
            nvb @ 0x20..=0x67
                if nvb & 15 < 8
                    && self.bits == usize::from(nvb >> 4) * 8 + usize::from(nvb & 7) =>
            {
                let known = self.bits - 16;
                let mut reply = vec![0; (40 - known).div_ceil(8)];
                for bit in 0..40 {
                    let value = (id[bit / 8] >> (bit % 8)) & 1;
                    if bit < known {
                        if (self.frame[2 + bit / 8] >> (bit % 8)) & 1 != value {
                            self.signal.raise(1 << 18);
                            return Some(());
                        }
                    } else {
                        let j = bit - known;
                        reply[j / 8] |= value << (j % 8);
                    }
                }
                self.frame = reply;
                self.bits = 40 - known;
                self.send(now, false)
            }
            0x70 if self.bits == 72
                && self.frame[2..7] == id
                && Bus::crc_a(&self.frame) == [0, 0] =>
            {
                self.frame = vec![if i == 0 {
                    self.selected = true;
                    self.signal.raise(1 << 19);
                    self.sel as u8
                } else {
                    self.cascade -= 1;
                    4
                }];
                self.bits = 8;
                self.send(now, true)
            }
            _ => {
                self.signal.raise(1 << 18);
                Some(())
            }
        }
    }
    pub fn advance(&mut self, now: u64, ram: &mut Dma<'_>) -> Option<()> {
        self.signal.due = None;
        match self.state {
            0 if self.sense => {
                self.signal.raise(2);
                if self.shorts & 1 != 0 {
                    self.activate(now)
                }
            }
            2 => {
                self.state = 3;
                self.signal.raise(1)
            }
            3 => {
                self.error |= 1;
                self.signal.raise(128);
            }
            4 => {
                self.state = 3;
                let bit = self.bits.checked_sub(1)?;
                self.phase = if self.frame[bit / 8] & (1 << (bit % 8)) == 0 {
                    20
                } else {
                    84
                };
                if self.regs[2] != 0 {
                    self.signal.due = Some(now + ticks(self.phase + u64::from(self.regs[1])));
                }
                self.last = Some(now);
                if self.auto & 1 == 0 && (!self.selected || self.frame.starts_with(&[0x50, 0])) {
                    return self.resolve(now);
                }
                if !self.rx {
                    return Some(());
                }
                self.rx = false;
                let n = self.frame.len().min(self.regs[4] as usize);
                let i = Bus::sram_offset(self.regs[3], n as u32)?;
                ram.get_mut(i..i + n)?.copy_from_slice(&self.frame[..n]);
                self.regs[8] = self.bits.min(n * 8) as u32;
                if n < self.frame.len() {
                    self.status |= 8
                }
                if self.regs[7] & 16 != 0 && (self.bits < 16 || Bus::crc_a(&self.frame) != [0, 0]) {
                    self.status |= 1
                }
                if self.status != 0 {
                    self.signal.raise(1 << 10);
                    if self.auto & 1 == 0 {
                        self.selected = false
                    }
                }
                self.signal.raise(64 | 1 << 11);
            }
            5 => {
                self.state = 6;
                self.signal.raise(8);
                self.signal.due = Some(now + ticks(128 * (self.bits + self.bits / 8 + 2) as u64))
            }
            6 => {
                self.state = 3;
                self.signal.raise(16 | 1 << 12);
                self.output
                    .push_back((std::mem::take(&mut self.frame), self.bits));
                self.bits = 0;
                if self.shorts & 32 != 0 {
                    self.receive()
                }
            }
            _ => return None,
        }
        Some(())
    }
    pub fn access(&mut self, now: u64, ram: &Dma<'_>, o: u32, w: Option<u32>) -> Option<u32> {
        match (o, w) {
            (0 | 4 | 8 | 12 | 28 | 36 | 40, None | Some(0)) => {}
            (0, Some(1)) => self.activate(now),
            (4 | 8, Some(1)) => {
                self.state = 0;
                self.sense = o == 8;
                self.rx = false;
                self.selected = false;
                self.signal.due = (self.sense && self.field).then_some(now + 1280)
            }
            (12, Some(1)) if self.state == 3 => {
                self.bits = self.regs[6] as usize;
                let n = self.bits.div_ceil(8);
                if n == 0 || n > self.regs[4] as usize {
                    return None;
                }
                let i = Bus::sram_offset(self.regs[3], n as u32)?;
                self.frame = ram.get(i..i + n)?.to_vec();
                self.signal.raise(1 << 20);
                self.send(now, self.regs[5] & 16 != 0)?;
            }
            (28, Some(1)) => self.receive(),
            (36 | 40, Some(1)) => {
                self.sleep = o == 40;
                self.selected = false;
                self.state = 3;
                self.signal.due = None
            }
            (0x200, Some(v)) if v & !35 != 0 => return None,
            (0x200, _) => return register(&mut self.shorts, w, 35),
            (0x404, _) => {
                self.error &= !w.unwrap_or(0);
                return Some(self.error);
            }
            (0x40c, _) => {
                self.status &= !w.unwrap_or(0);
                return Some(self.status);
            }
            (0x410, None) => return Some(self.state),
            (0x420, None) => return Some(self.sleep as u32),
            (0x43c, None) => return Some(if self.field { 3 } else { 0 }),
            (0x524, None) => return Some(self.regs[8]),
            (0x504..=0x50c, Some(_)) if self.state == 5 => return None,
            (0x504..=0x520, _) => {
                let max = match o {
                    0x504 | 0x508 => 65535,
                    0x50c => 3,
                    0x510 => !0,
                    0x514 => 511,
                    0x51c => 4095,
                    0x518 | 0x520 => {
                        if w.is_some_and(|v| !matches!(v, 5 | 7 | 21 | 23)) {
                            return None;
                        }
                        23
                    }
                    _ => return None,
                };
                return register(&mut self.regs[((o - 0x504) / 4) as usize], w, max);
            }
            (0x590..=0x598, _) => {
                return register(&mut self.uid[((o - 0x590) / 4) as usize], w, !0);
            }
            (0x59c, _) => return register(&mut self.auto, w, 3),
            (0x5a0, Some(v)) if v & 192 == 192 => return None,
            (0x5a0, _) => return register(&mut self.sens, w, 65535),
            (0x5a4, _) => return register(&mut self.sel, w, 255),
            _ => return None,
        }
        Some(0)
    }
}
