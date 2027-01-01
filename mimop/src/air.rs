//! Deterministic packet exchange. The caller routes transmissions to other boards
//! before advancing those boards past the start of reception.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Packet {
    /// Center frequency in MHz.
    pub frequency: u16,
    /// PHY identifier agreed between sender and receiver.
    pub mode: u8,
    pub start: u64,
    pub duration: u64,
    /// First transmitted bit in bit zero.
    pub bytes: Vec<u8>,
    /// Received power in dBm.
    pub level: i8,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Medium {
    pub packets: Vec<Packet>,
}

impl Medium {
    pub fn collision(&self, index: usize) -> bool {
        let p = &self.packets[index];
        self.packets.iter().enumerate().any(|(i, q)| {
            i != index
                && p.frequency == q.frequency
                && p.start < q.start.saturating_add(q.duration)
                && q.start < p.start.saturating_add(p.duration)
        })
    }
}
