//! An asynchronous serial line as the levels that a receiver samples on its pin.
use serde::{Deserialize, Serialize};

/// A receiver on a pin. It takes a falling edge as a start bit, unless the line is high again
/// by the middle of that bit, and samples every later bit in its middle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RxLine {
    high: bool,
    frame: Option<Frame>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Frame {
    start: u64,
    timing: FrameTiming,
    /// Level changes after the start, which went low.
    edges: Vec<u64>,
    due: u64,
}

/// What a receiver expects of a frame when it starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameTiming {
    /// Ticks per bit, as numerator and denominator.
    pub bit_ticks: (u64, u64),
    /// Bits between the start bit and the first stop bit.
    pub bits: u8,
}

/// The bits of a frame, as sampled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RxFrame {
    /// The data and parity bits, the first one in bit 0.
    pub bits: u16,
    /// The first stop bit. Low is a framing error, or a break if all other bits are low too.
    pub stop: bool,
}
impl RxFrame {
    pub fn is_break(&self) -> bool {
        !self.stop && self.bits == 0
    }
}

impl Frame {
    /// The middle of a bit, counted from the start bit.
    fn sample_tick(&self, bit: u8) -> u64 {
        let (num, den) = self.timing.bit_ticks;
        let ticks =
            (u128::from(2 * u16::from(bit) + 1) * u128::from(num)).div_ceil(2 * u128::from(den));
        self.start
            .saturating_add(ticks.try_into().unwrap_or(u64::MAX))
    }
    fn level(&self, bit: u8) -> bool {
        let at = self.sample_tick(bit);
        self.edges.iter().filter(|&&edge| edge <= at).count() % 2 == 1
    }
}

impl RxLine {
    pub fn new(high: bool) -> Self {
        Self { high, frame: None }
    }
    pub fn is_high(&self) -> bool {
        self.high
    }
    /// The level of the pin from `now` on. `timing` is `None` while the receiver is off. Take a
    /// frame that is [`due`](Self::due) first.
    pub fn set(&mut self, high: bool, now: u64, timing: Option<FrameTiming>) {
        if high == self.high {
            return;
        }
        self.high = high;
        if let Some(frame) = &mut self.frame {
            frame.edges.push(now);
            if high && now <= frame.sample_tick(0) {
                self.frame = None;
            }
        } else if let Some(timing) = timing
            && !high
        {
            let mut frame = Frame {
                start: now,
                timing,
                edges: vec![],
                due: 0,
            };
            frame.due = frame.sample_tick(timing.bits + 1);
            self.frame = Some(frame);
        }
    }
    /// When the stop bit of the current frame is sampled.
    pub fn due(&self) -> Option<u64> {
        self.frame.as_ref().map(|frame| frame.due)
    }
    /// Take the current frame if its stop bit has been sampled.
    pub fn take(&mut self, now: u64) -> Option<RxFrame> {
        let frame = self.frame.take_if(|frame| frame.due <= now)?;
        let bits = frame.timing.bits;
        Some(RxFrame {
            bits: (0..bits).fold(0, |word, bit| word | u16::from(frame.level(bit + 1)) << bit),
            stop: frame.level(bits + 1),
        })
    }
    /// Forget the current frame, as a receiver does that is switched off.
    pub fn abort(&mut self) -> bool {
        self.frame.take().is_some()
    }
    /// Whether a saved state can continue.
    pub fn is_valid(&self) -> bool {
        self.frame.iter().all(|frame| {
            let (num, den) = frame.timing.bit_ticks;
            num != 0 && den != 0 && frame.timing.bits <= 16
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const TIMING: FrameTiming = FrameTiming {
        bit_ticks: (25, 2),
        bits: 9,
    };

    /// Receives a frame of these bits, each `width` ticks long.
    fn receive(bits: u16, width: u64) -> RxFrame {
        let mut line = RxLine::new(true);
        // Start bit, nine bits and the stop bit.
        let levels = 1 << 10 | bits << 1;
        for i in 0..11 {
            line.set(levels >> i & 1 != 0, 100 + i * width / 2, Some(TIMING));
        }
        let due = line.due().unwrap();
        assert_eq!(due, 100 + 10 * 25 / 2 + 7);
        assert_eq!(line.take(due - 1), None);
        line.take(due).unwrap()
    }

    #[test]
    fn samples_the_middle_of_each_bit() {
        for bits in [0, 1, 0x155, 0x0aa, 0x1ff] {
            for width in [24, 25, 26] {
                let expected = RxFrame { bits, stop: true };
                assert_eq!(receive(bits, width), expected, "{bits:#x} {width}");
            }
        }
    }

    #[test]
    fn a_start_bit_lasts_half_a_bit() {
        let mut line = RxLine::new(true);
        line.set(false, 0, Some(TIMING));
        line.set(true, 7, None);
        assert_eq!(line.due(), None);
        line.set(false, 20, Some(TIMING));
        line.set(true, 28, None);
        assert!(line.due().is_some());
        assert!(line.abort());
    }

    #[test]
    fn a_long_low_level_is_one_break() {
        let mut line = RxLine::new(true);
        line.set(false, 0, Some(TIMING));
        assert!(line.take(1000).unwrap().is_break());
        line.set(true, 1000, Some(TIMING));
        assert_eq!(line.due(), None);
        line.set(false, 2000, None);
        assert_eq!(line.due(), None, "the receiver is off");
    }
}
