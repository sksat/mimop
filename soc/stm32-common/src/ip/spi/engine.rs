use super::SpiBus;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser::SerializeSeq};
use std::fmt;

pub(crate) fn frame_cycles(bits: u8, baud_rate_code: u32) -> u64 {
    u64::from(bits) * (2 << baud_rate_code)
}

pub(crate) fn wire_order(value: u32, bits: u8, lsb: bool) -> u32 {
    if lsb {
        value.reverse_bits() >> (32 - bits)
    } else {
        value & (u32::MAX >> (32 - bits))
    }
}

pub(crate) fn exchange(peer: &mut impl SpiBus, word: u16, bits: u8, lsb: bool) -> u16 {
    exchange_word(peer, word.into(), bits, lsb) as u16
}

/// Components see two exchanges for 17..=32 bits. Split in wire order
/// after full-frame reversal so even a one-bit prefix goes out first.
pub(crate) fn exchange_word(peer: &mut impl SpiBus, word: u32, bits: u8, lsb: bool) -> u32 {
    let wire = wire_order(word, bits, lsb);
    let high = if bits > 16 {
        u32::from(peer.exchange((wire >> 16) as u16, bits - 16)) << 16
    } else {
        0
    };
    let low = u32::from(peer.exchange(wire as u16, bits.min(16)));
    wire_order(high | low, bits, lsb)
}

const CAPACITY: usize = 16;
const MASK: usize = CAPACITY - 1;

/// Keep the largest H743 FIFO inline because every frame passes through it.
#[derive(Clone, Default)]
pub(crate) struct ByteFifo {
    buf: [u8; CAPACITY],
    head: u8,
    len: u8,
}

impl ByteFifo {
    pub(crate) fn len(&self) -> usize {
        usize::from(self.len)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn clear(&mut self) {
        self.len = 0;
        self.head = 0;
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        self.len = self.len().min(len) as u8;
    }

    pub(crate) fn push_word(&mut self, word: u32, width: usize) {
        debug_assert!(width <= 4);
        assert!(self.len() + width <= CAPACITY);
        let tail = usize::from(self.head) + self.len();
        let bytes = word.to_le_bytes();
        if width >= 1 {
            self.buf[tail & MASK] = bytes[0];
        }
        if width >= 2 {
            self.buf[(tail + 1) & MASK] = bytes[1];
        }
        if width >= 3 {
            self.buf[(tail + 2) & MASK] = bytes[2];
        }
        if width >= 4 {
            self.buf[(tail + 3) & MASK] = bytes[3];
        }
        self.len += width as u8;
    }

    pub(crate) fn pop_word(&mut self, width: usize) -> u32 {
        debug_assert!(width <= 4);
        let count = width.min(self.len());
        let head = usize::from(self.head);
        let mut bytes = [0; 4];
        if count >= 1 {
            bytes[0] = self.buf[head & MASK];
        }
        if count >= 2 {
            bytes[1] = self.buf[(head + 1) & MASK];
        }
        if count >= 3 {
            bytes[2] = self.buf[(head + 2) & MASK];
        }
        if count >= 4 {
            bytes[3] = self.buf[(head + 3) & MASK];
        }
        self.head = ((head + count) & MASK) as u8;
        self.len -= count as u8;
        u32::from_le_bytes(bytes)
    }

    fn iter(&self) -> impl Iterator<Item = &u8> {
        (0..self.len()).map(|i| &self.buf[(usize::from(self.head) + i) & MASK])
    }
}

impl fmt::Debug for ByteFifo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

// Preserve the VecDeque<u8> sequence encoding for existing saved states.
impl Serialize for ByteFifo {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.len()))?;
        for byte in self.iter() {
            seq.serialize_element(byte)?;
        }
        seq.end()
    }
}

impl<'de> Deserialize<'de> for ByteFifo {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> de::Visitor<'de> for Visitor {
            type Value = ByteFifo;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "an SPI FIFO of at most {CAPACITY} bytes")
            }

            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<ByteFifo, A::Error> {
                let mut fifo = ByteFifo::default();
                while let Some(byte) = seq.next_element()? {
                    if fifo.len() == CAPACITY {
                        return Err(de::Error::invalid_length(CAPACITY + 1, &self));
                    }
                    fifo.buf[fifo.len()] = byte;
                    fifo.len += 1;
                }
                Ok(fifo)
            }
        }

        deserializer.deserialize_seq(Visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::ByteFifo;
    use std::collections::VecDeque;

    #[test]
    fn wrapped_words_and_saved_bytes() {
        let mut fifo = ByteFifo::default();
        for _ in 0..3 {
            fifo.push_word(0x04030201, 4);
            assert_eq!(fifo.pop_word(4), 0x04030201);
        }
        fifo.push_word(0x2211, 2);
        fifo.push_word(0xccbbaa, 3);
        fifo.push_word(0xdd, 1);
        fifo.truncate(5);
        fifo.push_word(0xffee, 2);

        let expected = VecDeque::from([0x11u8, 0x22, 0xaa, 0xbb, 0xcc, 0xee, 0xff]);
        let binary = postcard::to_allocvec(&expected).unwrap();
        let json = serde_json::to_vec(&expected).unwrap();
        assert_eq!(postcard::to_allocvec(&fifo).unwrap(), binary);
        assert_eq!(serde_json::to_vec(&fifo).unwrap(), json);
        for mut queue in [
            fifo,
            postcard::from_bytes(&binary).unwrap(),
            serde_json::from_slice(&json).unwrap(),
        ] {
            assert_eq!(queue.pop_word(1), 0x11);
            assert_eq!(queue.pop_word(4), 0xccbbaa22);
            assert_eq!(queue.pop_word(4), 0xffee);
            assert!(queue.is_empty());
            assert_eq!(queue.pop_word(2), 0);
        }
    }

    #[test]
    fn oversized_saved_fifo_rejected() {
        let oversized = VecDeque::from([0u8; 17]);
        let binary = postcard::to_allocvec(&oversized).unwrap();
        let json = serde_json::to_vec(&oversized).unwrap();
        assert!(postcard::from_bytes::<ByteFifo>(&binary).is_err());
        assert!(serde_json::from_slice::<ByteFifo>(&json).is_err());
    }
}
