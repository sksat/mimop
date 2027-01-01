//! Serial audio uses signed, right-aligned samples and the board's virtual time.
use crate::time::Tick;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioStandard {
    Philips,
    Left,
    Right,
    PcmShort,
    PcmLong,
}

impl AudioStandard {
    /// Word select during the given bit, before optional polarity inversion.
    pub fn ws(self, right: bool, bit: u8, slot: u8) -> bool {
        let last = bit + 1 == slot;
        match self {
            Self::Philips => right ^ last,
            Self::Left | Self::Right => !right,
            Self::PcmShort => last,
            Self::PcmLong => last || bit < 12,
        }
    }

    pub fn data_bit(self, value: i32, width: u8, slot: u8, bit: u8) -> bool {
        let end = if self == Self::Right { slot } else { width };
        bit < end && end - bit <= width && value & (1 << (end - bit - 1)) != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioSample {
    pub tick: Tick,
    pub channel: u8,
    pub value: i32,
}

const LIMIT: usize = 65536;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AudioPort {
    input: VecDeque<AudioSample>,
    output: VecDeque<AudioSample>,
    pub dropped: u64,
}

impl AudioPort {
    pub fn enqueue(&mut self, sample: AudioSample) -> Result<(), &'static str> {
        if self.input.len() >= LIMIT {
            return Err("audio input queue full");
        }
        if self
            .input
            .back()
            .is_some_and(|last| last.tick > sample.tick)
        {
            return Err("audio input timestamps must be ordered");
        }
        self.input.push_back(sample);
        Ok(())
    }

    /// Preserve samples for other channels when the receiver reads a single slot.
    pub fn input(&mut self, tick: Tick, channel: u8) -> i32 {
        self.input
            .iter()
            .take_while(|s| s.tick <= tick)
            .position(|s| s.channel == channel)
            .and_then(|i| self.input.remove(i))
            .map_or(0, |s| s.value)
    }

    pub fn capture(&mut self, sample: AudioSample) {
        if self.output.len() == LIMIT {
            self.output.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.output.push_back(sample);
    }

    pub fn take(&mut self) -> Option<AudioSample> {
        self.output.pop_front()
    }

    pub fn valid(&self) -> bool {
        self.output.len() <= LIMIT
            && self.input.len() <= LIMIT
            && self.input.iter().map(|s| s.tick).is_sorted()
    }
}
