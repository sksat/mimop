use super::SpiPeer;
use std::collections::VecDeque;

pub(crate) fn frame_cycles(bits: u8, baud_rate_code: u32) -> u64 {
    u64::from(bits) * (2 << baud_rate_code)
}

fn wire_order(value: u16, bits: u8, lsb: bool) -> u16 {
    if lsb {
        value.reverse_bits() >> (16 - bits)
    } else {
        value & (u16::MAX >> (16 - bits))
    }
}

pub(crate) fn exchange(peer: &mut impl SpiPeer, word: u16, bits: u8, lsb: bool) -> u16 {
    let response = peer.exchange(wire_order(word, bits, lsb), bits);
    wire_order(response, bits, lsb)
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
