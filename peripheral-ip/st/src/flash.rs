//! One outstanding flash operation. Array writes become visible at completion.
use mimop_core::time::Tick;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Operation {
    pub due: Tick,
    start: usize,
    len: usize,
    data: Option<u64>,
}
impl Operation {
    pub fn new(now: Tick, hz: u32, us: u64, start: usize, len: usize, data: Option<u64>) -> Self {
        let ticks = (u64::from(hz) * us).div_ceil(1_000_000).max(1);
        Self {
            due: Tick(now.0.saturating_add(ticks)),
            start,
            len,
            data,
        }
    }
    pub fn overlaps(&self, start: usize, end: usize) -> bool {
        self.start < end && self.start.saturating_add(self.len) > start
    }
    pub fn apply(self, flash: &mut [u8]) {
        let Some(dst) = flash.get_mut(self.start..self.start.saturating_add(self.len)) else {
            return;
        };
        if let Some(value) = self.data {
            for (byte, bits) in dst.iter_mut().zip(value.to_le_bytes()) {
                *byte &= bits;
            }
        } else {
            dst.fill(255)
        }
    }
}
