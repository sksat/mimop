use super::SpiPeer;
use std::collections::VecDeque;

pub(crate) fn frame_cycles(bits: u8, baud_rate_code: u32) -> u64 {
    u64::from(bits) * (2 << baud_rate_code)
}

fn wire_order(value: u32, bits: u8, lsb: bool) -> u32 {
    if lsb {
        value.reverse_bits() >> (32 - bits)
    } else {
        value & (u32::MAX >> (32 - bits))
    }
}

pub(crate) fn exchange(peer: &mut impl SpiPeer, word: u16, bits: u8, lsb: bool) -> u16 {
    exchange_word(peer, word.into(), bits, lsb) as u16
}

/// Device models see two exchanges for 17..=32 bits. Split in wire order
/// after full-frame reversal so even a one-bit prefix goes out first.
pub(crate) fn exchange_word(peer: &mut impl SpiPeer, word: u32, bits: u8, lsb: bool) -> u32 {
    let wire = wire_order(word, bits, lsb);
    let high = if bits > 16 {
        u32::from(peer.exchange((wire >> 16) as u16, bits - 16)) << 16
    } else {
        0
    };
    let low = u32::from(peer.exchange(wire as u16, bits.min(16)));
    wire_order(high | low, bits, lsb)
}

pub(crate) fn pop(queue: &mut VecDeque<u8>, width: usize) -> u32 {
    let mut bytes = [0; 4];
    for byte in &mut bytes[..width] {
        *byte = queue.pop_front().unwrap_or_default();
    }
    u32::from_le_bytes(bytes)
}

pub(crate) fn push(queue: &mut VecDeque<u8>, word: u32, width: usize) {
    queue.extend(&word.to_le_bytes()[..width]);
}
