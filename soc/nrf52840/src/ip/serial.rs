use super::*;
use crate::bus::{RAM, SIZE};

#[derive(Default, Serialize, Deserialize)]
pub struct Dma {
    ptr: u32,
    max: u32,
    list: u32,
    pub start: usize,
    pub count: usize,
    pub amount: usize,
}
impl Dma {
    pub fn latch(&mut self) -> Option<()> {
        let start = self.ptr.wrapping_sub(RAM);
        if self.max != 0 && start > SIZE - self.max {
            return None;
        }
        // EasyDMA ArrayList reserves a fixed-size element even on a short transaction.
        if self.list == 1 {
            self.ptr = self.ptr.wrapping_add(self.max)
        }
        self.start = start as usize;
        self.count = self.max as usize;
        self.amount = 0;
        Some(())
    }
    pub fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0 => reg(&mut self.ptr, w),
            4 if w.unwrap_or(0) <= 65535 => reg(&mut self.max, w),
            8 if w.is_none() => Some(self.amount as u32),
            12 if w.unwrap_or(0) <= 1 => reg(&mut self.list, w),
            _ => None,
        }
    }
    pub fn pending(&self) -> bool {
        self.amount < self.count
    }
    pub fn next(&mut self) -> Option<usize> {
        if !self.pending() {
            return None;
        }
        let i = self.start + self.amount;
        self.amount += 1;
        Some(i)
    }
    pub fn valid(&self) -> bool {
        self.list <= 1
            && self.max <= 65535
            && self.amount <= self.count
            && (self.count == 0 || self.start.saturating_add(self.count) <= SIZE as usize)
    }
}
pub fn reg(r: &mut u32, w: Option<u32>) -> Option<u32> {
    if let Some(v) = w {
        *r = v
    }
    Some(*r)
}
pub fn psel(r: &mut u32, w: Option<u32>, enabled: bool) -> Option<u32> {
    if let Some(v) = w
        && (enabled || (v >> 31 == 0 && v >= 48))
    {
        return None;
    }
    reg(r, w)
}
pub fn event_mask(o: u32) -> u32 {
    1 << ((o - 0x100) / 4)
}
pub fn signal(events: &mut Events, out: &mut Vec<u32>, base: u32, o: u32) {
    events.flags |= event_mask(o);
    out.push(base + o)
}
pub struct Context<'a> {
    pub now: u64,
    pub base: u32,
    pub(crate) ram: crate::bus::power::Dma<'a>,
    pub discard: u8,
    pub failure: &'a mut Option<String>,
    pub out: &'a mut Vec<u32>,
    pub pads: u64,
}

pub fn irq(events: Events, implemented: impl Fn(u32) -> bool) -> bool {
    let mut pending = events.flags & events.enabled;
    while pending != 0 {
        if implemented(0x100 + 4 * pending.trailing_zeros()) {
            return true;
        }
        pending &= pending - 1;
    }
    false
}

impl Context<'_> {
    pub fn byte(&mut self, i: usize) -> &mut u8 {
        if !self.ram.power.accessible(i, 1) {
            *self.failure = Some("serial EasyDMA to unpowered RAM".into());
            return &mut self.discard;
        }
        &mut self.ram.bytes[i]
    }
}
