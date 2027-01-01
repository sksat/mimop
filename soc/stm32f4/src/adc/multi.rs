//! RM0390 §13.9. The ADC1 data port and the common DMA port have separate lifetimes.
use super::*;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct Multi {
    alternate: usize,
    first: Option<u32>,
    last: u32,
    fifo: std::collections::VecDeque<u32>,
}

impl Multi {
    pub(crate) fn valid(&self) -> bool {
        self.alternate < 3 && self.fifo.len() <= 3
    }
    pub(crate) fn peek(&self) -> u32 {
        self.fifo.front().copied().unwrap_or(self.last)
    }
    pub(crate) fn read(&mut self) -> u32 {
        if let Some(v) = self.fifo.pop_front() {
            self.last = v;
        }
        self.last
    }
    pub(crate) fn pending(&self) -> bool {
        !self.fifo.is_empty()
    }
    /// The converters that share the common data register in this mode.
    pub(crate) fn concerned(ccr: u32) -> usize {
        match ccr & 31 {
            1 | 2 | 6 | 7 => 2,
            17 | 18 | 22 | 23 => 3,
            _ => 0,
        }
    }
    /// Returns true when `raw` is lost. RM0390 §13.9: the requests stop until software
    /// clears OVR, and the data already waiting stay valid.
    pub(crate) fn collect(&mut self, ccr: u32, raw: u32) -> bool {
        let dma = ccr >> 14 & 3;
        let data = if dma == 1 {
            raw
        } else if let Some(first) = self.first.take() {
            if dma == 3 {
                first & 255 | (raw & 255) << 8
            } else {
                first | raw << 16
            }
        } else {
            self.first = Some(raw);
            return false;
        };
        if dma == 0 {
            self.last = data;
        } else if self.fifo.len() < 3 {
            self.fifo.push_back(data);
        } else {
            return true;
        }
        false
    }
    /// Results after an overrun start a new pair.
    pub(crate) fn unpair(&mut self) {
        self.first = None;
    }
    pub(crate) fn propagate(&mut self, master: &mut Adc, slaves: &mut [Adc], now: Tick) {
        let mode = master.ccr & 15;
        let count = if master.ccr & 16 == 0 { 2 } else { 3 };
        let starts = std::mem::take(&mut master.starts);
        if mode == 0 || starts == 0 {
            return;
        }
        let mut delay = 0;
        let alternate = matches!(mode, 2 | 9);
        for (i, adc) in slaves.iter_mut().take(count - 1).enumerate() {
            if mode == 7 {
                let prev = if i == 0 {
                    master.sample_cycles()
                } else {
                    adc.sample_cycles()
                };
                delay += (5 + u64::from(master.ccr >> 8 & 15)).max(prev + 2);
            }
            if !adc.clock_enabled || adc.regs[2] & bit::ADON == 0 {
                continue;
            }
            if starts & 1 != 0 && matches!(mode, 1 | 2 | 6 | 7) {
                adc.start_regular(now);
                adc.remaining += delay;
                adc.sample_remaining += delay;
            }
            if starts & 2 != 0 && (matches!(mode, 1 | 5) || alternate && self.alternate == i + 1) {
                adc.start_injected(now);
            }
            adc.starts = 0;
        }
        if alternate && starts & 2 != 0 {
            self.alternate = (self.alternate + 1) % count;
            master.skip_injected = self.alternate != 0;
        }
    }
}
