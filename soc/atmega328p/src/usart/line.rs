//! Frames as levels on the TXD and RXD wires (sections 20.4 and 20.8).
use super::RxFrame;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Format {
    pub(super) data_bits: u8,
    /// Whether the number of ones is odd, parity bit included.
    pub(super) parity: Option<bool>,
    pub(super) stop_bits: u8,
}

impl Format {
    pub(super) fn bits(self) -> u8 {
        1 + self.data_bits + u8::from(self.parity.is_some()) + self.stop_bits
    }

    fn data(self, byte: u8, bit9: bool) -> u16 {
        (u16::from(byte) | u16::from(bit9) << 8) & ((1 << self.data_bits) - 1)
    }

    /// The levels of a frame, its start bit first. The line is high behind it.
    pub(super) fn encode(self, frame: &RxFrame) -> u16 {
        let data = self.data(frame.byte, frame.bit9);
        let mut levels = data << 1;
        let mut end = 1 + self.data_bits;
        if let Some(odd) = self.parity {
            let level = (data.count_ones() % 2 == 1) != (odd != frame.parity_error);
            levels |= u16::from(level) << end;
            end += 1;
        }
        levels |= u16::from(!frame.frame_error) << end;
        levels | !0 << (end + 1)
    }

    fn decode(self, levels: u16) -> RxFrame {
        let data = (levels >> 1) & ((1 << self.data_bits) - 1);
        let mut end = 1 + self.data_bits;
        let mut parity_error = false;
        if let Some(odd) = self.parity {
            let level = levels >> end & 1 != 0;
            parity_error = level != ((data.count_ones() % 2 == 1) != odd);
            end += 1;
        }
        RxFrame {
            byte: data as u8,
            bit9: data >> 8 != 0,
            frame_error: levels >> end & 1 == 0,
            parity_error,
        }
    }

    /// Bits up to the first stop bit. The receiver ignores the second one.
    fn received_bits(self) -> u8 {
        self.bits() - self.stop_bits + 1
    }
}

/// The sampling of an asynchronous bit (section 20.8.2).
#[derive(Debug, Clone, Copy)]
pub(super) struct Sampling {
    /// System clocks between two samples.
    pub(super) clocks: u32,
    /// Samples per bit, 16 or 8.
    pub(super) per_bit: u32,
}

impl Sampling {
    /// The first of the three samples that decide a bit, counted from 1.
    fn first_vote(self) -> u32 {
        self.per_bit / 2
    }
}

/// The receive shift register behind the RXD pin.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Receiver {
    /// The line was high, so that a low level is a start bit.
    ready: bool,
    frame: Option<Collecting>,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Collecting {
    levels: u16,
    count: u8,
    /// Clocks up to the next sample of an asynchronous frame.
    left: u32,
    votes: u8,
    ones: u8,
    /// The frame started while no space was left for it.
    lost: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Received {
    Nothing,
    /// A start bit, which shows an overrun.
    Started,
    Frame(RxFrame),
}

impl Receiver {
    /// Whether a further clock edge can change something.
    pub(super) fn listens(&self, level: bool) -> bool {
        self.frame.is_some() || self.ready != level
    }

    pub(super) fn next_sample_in(&self) -> Option<u64> {
        self.frame.map(|frame| frame.left.into())
    }

    /// The RXD pin has this level, in asynchronous mode.
    pub(super) fn observe(&mut self, level: bool, sampling: Sampling) {
        if self.frame.is_none() {
            if self.ready && !level {
                self.start((sampling.first_vote() - 1) * sampling.clocks);
            }
            self.ready = level;
        }
    }

    /// The line has this level outside the times at which the receiver looks for a start bit.
    pub(super) fn pass(&mut self, level: bool) {
        if self.frame.is_none() {
            self.ready = level;
        }
    }

    fn start(&mut self, left: u32) {
        self.frame = Some(Collecting {
            levels: 0,
            count: 0,
            left,
            votes: 0,
            ones: 0,
            lost: false,
        });
    }

    /// Advance an asynchronous frame by at most its next sample.
    pub(super) fn advance(
        &mut self,
        clocks: u64,
        level: bool,
        sampling: Sampling,
        format: Format,
        full: bool,
    ) -> Received {
        let Some(frame) = &mut self.frame else {
            return Received::Nothing;
        };
        frame.left -= clocks as u32;
        if frame.left != 0 {
            return Received::Nothing;
        }
        frame.ones += u8::from(level);
        frame.votes += 1;
        if frame.votes < 3 {
            frame.left = sampling.clocks;
            return Received::Nothing;
        }
        let bit = frame.ones >= 2;
        frame.votes = 0;
        frame.ones = 0;
        frame.left = (sampling.per_bit - 2) * sampling.clocks;
        if frame.count == 0 && bit {
            // Noise, not a start bit.
            self.frame = None;
            self.ready = level;
            return Received::Nothing;
        }
        let received = self.push(bit, format, full);
        if self.frame.is_none() {
            self.ready = level;
        }
        received
    }

    /// A clock edge of the synchronous mode samples this level.
    pub(super) fn clock(&mut self, level: bool, format: Format, full: bool) -> Received {
        if self.frame.is_none() {
            if level || !self.ready {
                self.ready = level;
                return Received::Nothing;
            }
            self.start(1);
        }
        let received = self.push(level, format, full);
        if self.frame.is_none() {
            self.ready = level;
        }
        received
    }

    fn push(&mut self, bit: bool, format: Format, full: bool) -> Received {
        let Some(frame) = &mut self.frame else {
            return Received::Nothing;
        };
        frame.levels |= u16::from(bit) << frame.count;
        frame.count += 1;
        if frame.count == 1 {
            frame.lost = full;
            return if full {
                Received::Started
            } else {
                Received::Nothing
            };
        }
        if frame.count < format.received_bits() {
            return Received::Nothing;
        }
        let Collecting { levels, lost, .. } = *frame;
        self.frame = None;
        if lost {
            Received::Nothing
        } else {
            Received::Frame(format.decode(levels))
        }
    }

    pub(super) fn is_valid(&self) -> bool {
        self.frame
            .is_none_or(|f| f.left != 0 && f.count < 13 && f.votes < 3 && f.ones <= f.votes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SAMPLING: Sampling = Sampling {
        clocks: 3,
        per_bit: 16,
    };

    fn receive(levels: u16, bits: u8, format: Format, bit_clocks: u32) -> Option<RxFrame> {
        let mut receiver = Receiver::default();
        receiver.observe(true, SAMPLING);
        for clock in 0..u32::from(bits) * bit_clocks {
            let level = levels >> (clock / bit_clocks) & 1 != 0;
            receiver.observe(level, SAMPLING);
            if let Received::Frame(frame) = receiver.advance(1, level, SAMPLING, format, false) {
                return Some(frame);
            }
        }
        None
    }

    proptest! {
        #[test]
        fn a_frame_survives_the_wire(
            byte: u8, bit9: bool, frame_error: bool, parity_error: bool,
            data_bits in 5u8..=9, parity: Option<bool>, stop_bits in 1u8..=2,
            // Table 20-2 recommends at most 2 % of error.
            bit_clocks in 47u32..=49,
        ) {
            let format = Format { data_bits, parity, stop_bits };
            let frame = RxFrame {
                byte: byte & (0xffu16 >> (8 - data_bits.min(8))) as u8,
                bit9: bit9 && data_bits == 9,
                frame_error,
                parity_error: parity_error && parity.is_some(),
            };
            let levels = format.encode(&frame);
            prop_assert_eq!(receive(levels, format.bits(), format, bit_clocks), Some(frame));

            let mut receiver = Receiver::default();
            receiver.clock(true, format, false);
            let mut received = Received::Nothing;
            for bit in 0..format.received_bits() {
                prop_assert_eq!(received, Received::Nothing);
                received = receiver.clock(levels >> bit & 1 != 0, format, false);
            }
            prop_assert_eq!(received, Received::Frame(frame));
        }
    }

    #[test]
    fn a_short_low_level_is_noise() {
        let format = Format {
            data_bits: 8,
            parity: None,
            stop_bits: 1,
        };
        let mut receiver = Receiver::default();
        receiver.observe(true, SAMPLING);
        receiver.observe(false, SAMPLING);
        assert_eq!(receiver.next_sample_in(), Some(7 * 3));
        receiver.advance(21, false, SAMPLING, format, false);
        receiver.advance(3, true, SAMPLING, format, false);
        receiver.advance(3, true, SAMPLING, format, false);
        assert_eq!(receiver.next_sample_in(), None);
    }
}
