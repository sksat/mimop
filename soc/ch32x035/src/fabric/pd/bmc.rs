//! USB PD physical layer, RM §21.1 and Microchip AN1974 table 1.
const DATA: [u8; 16] = [
    30, 9, 20, 21, 10, 11, 14, 15, 18, 19, 22, 23, 26, 27, 28, 29,
];
const ORDERS: [(u8, [u8; 4]); 5] = [
    (0, [24, 24, 24, 17]),
    (0x50, [24, 24, 6, 6]),
    (0x44, [24, 6, 24, 6]),
    (0xa9, [7, 7, 7, 25]),
    (0x61, [7, 24, 7, 6]),
];
fn crc(bytes: &[u8]) -> [u8; 4] {
    let mut rem = u32::MAX;
    for &byte in bytes {
        rem ^= byte as u32;
        for _ in 0..8 {
            rem = (rem >> 1) ^ if rem & 1 != 0 { 0xedb88320 } else { 0 };
        }
    }
    (!rem).to_le_bytes()
}
pub(super) fn encode(selector: u8, payload: &[u8]) -> Result<Vec<bool>, String> {
    let (_, order) = ORDERS
        .iter()
        .find(|(sel, _)| *sel == selector)
        .ok_or("unsupported PD ordered set")?;
    let mut codes = order.to_vec();
    if selector & 1 == 0 {
        for byte in payload.iter().copied().chain(crc(payload)) {
            codes.extend([DATA[byte as usize & 15], DATA[byte as usize >> 4]]);
        }
        codes.push(13);
    } else if !payload.is_empty() {
        return Err("PD reset carries no payload".into());
    }
    let bits = (0..64).map(|i| i % 2 == 1).chain(
        codes
            .into_iter()
            .flat_map(|v| (0..5).map(move |i| v & (1 << i) != 0)),
    );
    let mut level = false;
    let mut wire = Vec::new();
    for bit in bits {
        level = !level;
        wire.push(level);
        level ^= bit;
        wire.push(level);
    }
    Ok(wire)
}
pub(super) fn decode(wire: &[bool]) -> Result<(u8, Vec<u8>), String> {
    if !(168..=2 * (89 + 5100)).contains(&wire.len()) || !(wire.len() - 128).is_multiple_of(10) {
        return Err("invalid PD frame length".into());
    }
    let mut bits = Vec::new();
    for (i, pair) in wire.as_chunks::<2>().0.iter().enumerate() {
        if i != 0 && wire[2 * i - 1] == pair[0] {
            return Err("missing BMC transition".into());
        }
        let bit = pair[0] != pair[1];
        if i >= 64 {
            bits.push(bit as u8)
        } else if bit != (i % 2 == 1) {
            return Err("invalid PD preamble".into());
        }
    }
    let codes: Vec<_> = bits
        .as_chunks::<5>()
        .0
        .iter()
        .map(|c| c.iter().rev().fold(0, |a, b| a * 2 + b))
        .collect();
    let &(sel, _) = ORDERS
        .iter()
        .find(|(_, o)| o == &codes[..4])
        .ok_or("unsupported PD ordered set")?;
    if sel & 1 != 0 && codes.len() == 4 {
        return Ok((sel, vec![]));
    }
    if sel & 1 != 0 || codes.len() < 13 || codes.len() % 2 == 0 || codes.last() != Some(&13) {
        return Err("invalid PD EOP".into());
    }
    let nibble = |c| {
        DATA.iter()
            .position(|&n| n == c)
            .map(|v| v as u8)
            .ok_or("invalid PD 4b5b code")
    };
    let mut bytes = Vec::new();
    for pair in codes[4..codes.len() - 1].as_chunks::<2>().0 {
        bytes.push(nibble(pair[0])? | (nibble(pair[1])? << 4));
    }
    let n = bytes.len() - 4;
    if crc(&bytes[..n]) != bytes[n..] {
        return Err("invalid PD CRC".into());
    }
    Ok((sel, bytes))
}
