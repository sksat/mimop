use super::{Bus, Signal, V7mBus, register};
use crate::bus::Dma;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

impl Bus {
    /// FIR taps in newest-first order. A one bit is +1 and a zero bit is −1.
    pub fn set_pdm_filter(&mut self, taps: &[f64]) -> Result<(), &'static str> {
        if self.pdm.left != 0 || taps.iter().any(|x| !x.is_finite()) {
            return Err("invalid PDM filter or acquisition running");
        }
        self.pdm.taps = taps.to_vec();
        Ok(())
    }

    /// Queue a microphone frame in PCM units at the reset gain. Missing frames are silent.
    pub fn push_pdm_frame(&mut self, falling: i16, rising: i16) {
        self.pdm.samples.push_back([falling, rising])
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Pdm {
    pub signal: Signal,
    pub samples: VecDeque<[i16; 2]>,
    enabled: u32,
    clock: u32,
    mode: u32,
    gain: [u32; 2],
    ratio: u32,
    pins: [u32; 2],
    ptr: u32,
    count: u32,
    next: u32,
    left: u32,
    stopping: bool,
    pub taps: Vec<f64>,
    history: [VecDeque<i8>; 2],
    delayed: VecDeque<(u64, [i16; 2])>,
    phase: u32,
}
impl Default for Pdm {
    fn default() -> Self {
        Self {
            signal: Default::default(),
            samples: VecDeque::new(),
            enabled: 0,
            clock: 0x08400000,
            mode: 0,
            gain: [40; 2],
            ratio: 0,
            pins: [!0; 2],
            ptr: 0,
            count: 0,
            next: 0,
            left: 0,
            stopping: false,
            taps: vec![],
            history: Default::default(),
            delayed: Default::default(),
            phase: 0,
        }
    }
}

fn divisor(clock: u32) -> Option<u64> {
    Some(match clock {
        0x08000000 => 32,
        0x08400000 => 31,
        0x08800000 => 30,
        0x09800000 => 26,
        0x0a000000 => 25,
        0x0a800000 => 24,
        _ => return None,
    })
}
impl Pdm {
    pub(super) fn pins(&self) -> u64 {
        if self.enabled == 0 {
            return 0;
        }
        super::pin_functions::pin_mask(self.pins)
    }
    pub fn valid(&self) -> bool {
        self.signal.valid(7)
            && self.mode < 4
            && self.ratio <= 1
            && self.gain.iter().all(|g| *g <= 80)
            && divisor(self.clock).is_some()
            && self.left <= 32767
            && self.signal.due.is_some() == (self.left > 0)
            && (self.left == 0 || Bus::sram_offset(self.next, self.left * 2).is_some())
    }
    fn latch(&mut self) -> Option<()> {
        if self.count == 0 || self.ptr & 3 != 0 {
            return None;
        }
        Bus::sram_offset(self.ptr, 2 * self.count)?;
        self.next = self.ptr;
        self.left = self.count;
        self.signal.raise(1);
        Some(())
    }
    pub fn clock_pin(&self) -> (u64, u64) {
        if self.left == 0 || self.pins[0] >= 48 {
            return (0, 0);
        }
        let m = 1u64 << self.pins[0];
        (m, if self.phase & 1 != 0 { m } else { 0 })
    }
    fn interval(&self) -> Option<u64> {
        if self.pins[0] < 48 || !self.taps.is_empty() {
            divisor(self.clock)
        } else {
            self.period()
        }
    }
    fn period(&self) -> Option<u64> {
        Some(2 * divisor(self.clock)? * if self.ratio == 0 { 64 } else { 80 })
    }
    pub fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Option<u32> {
        let running = self.signal.due.is_some();
        match (o, w) {
            (0 | 4, None | Some(0)) => {}
            (0, Some(1)) if self.enabled == 1 && !running => {
                self.phase = 0;
                self.delayed.clear();
                self.history = Default::default();
                if !self.taps.is_empty() && self.pins[1] >= 48 {
                    return None;
                }
                self.latch()?;
                self.signal.due = Some(now + self.interval()?)
            }
            (4, Some(1)) if running => self.stopping = true,
            (0x560, _) => return register(&mut self.ptr, w, !0),
            (0x564, _) => return register(&mut self.count, w, 32767),
            (0x518 | 0x51c, _) => {
                return register(&mut self.gain[((o - 0x518) / 4) as usize], w, 80);
            }
            (_, Some(_)) if running => return None,
            (0x500, _) => return register(&mut self.enabled, w, 1),
            (0x504, Some(v)) if divisor(v).is_none() => return None,
            (0x504, _) => return register(&mut self.clock, w, !0),
            (0x508, _) => return register(&mut self.mode, w, 3),
            (0x520, _) => return register(&mut self.ratio, w, 1),
            (0x540 | 0x544, _) => {
                return register(&mut self.pins[((o - 0x540) / 4) as usize], w, !0);
            }
            _ => return None,
        }
        Some(0)
    }
    pub fn advance(&mut self, now: u64, pads: u64, ram: &mut Dma<'_>) -> Option<()> {
        if self.pins[0] < 48 || !self.taps.is_empty() {
            self.phase += 1;
            if !self.taps.is_empty() {
                let bits = &mut self.history[(self.phase & 1) as usize];
                bits.push_front(if pads & (1 << self.pins[1]) != 0 {
                    1
                } else {
                    -1
                });
                bits.truncate(self.taps.len());
            }
            if self.phase < 128 + 32 * self.ratio {
                self.signal.due = Some(now + self.interval()?);
                return Some(());
            }
            self.phase = 0;
        }
        let frame = if self.taps.is_empty() {
            self.samples.pop_front().unwrap_or_default()
        } else {
            let frame = std::array::from_fn(|i| {
                let raw = self.history[i]
                    .iter()
                    .zip(&self.taps)
                    .map(|(b, t)| f64::from(*b) * t)
                    .sum::<f64>();
                (raw * 32768.0 * 10f64.powf(3.2 / 20.0)).round() as i16
            });
            self.delayed.push_back((now + 320000, frame));
            if self.delayed.front()?.0 <= now {
                self.delayed.pop_front()?.1
            } else {
                [0; 2]
            }
        };
        for channel in 0..(2 - (self.mode & 1) as usize).min(self.left as usize) {
            let sample = frame[channel ^ (self.mode >> 1) as usize];
            let scale = 10f64.powf((self.gain[channel] as f64 - 40.) / 40.);
            let value = (f64::from(sample) * scale).round() as i16;
            let i = Bus::sram_offset(self.next, 2)?;
            ram.get_mut(i..i + 2)?.copy_from_slice(&value.to_le_bytes());
            self.left -= 1;
            self.next += 2;
        }
        if self.stopping {
            self.stopping = false;
            self.left = 0;
            self.signal.due = None;
            self.signal.raise(6);
        } else {
            if self.left == 0 {
                self.signal.raise(4);
                self.latch()?
            }
            self.signal.due = Some(now + self.interval()?);
        }
        Some(())
    }
}
