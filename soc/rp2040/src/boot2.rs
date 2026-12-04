//! RP2040 boot2 recognition and Cortex-M vector-table selection.

use crate::bus::ArbitratedBus;

const XIP_BASE: u32 = 0x1000_0000;

/// CRC-32/MPEG-2, as used by the RP2040 boot ROM for boot2 (datasheet §2.8.1.3.1).
pub fn boot2_crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}

pub fn has_valid_boot2(bytes: &[u8]) -> bool {
    bytes.len() == 256
        && boot2_crc32(&bytes[..252]) == u32::from_le_bytes(bytes[252..256].try_into().unwrap())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VectorTable {
    pub vtor: u32,
    pub initial_sp: u32,
    pub entry_point: u32,
}

fn read_word(bus: &ArbitratedBus, addr: u32) -> Option<u32> {
    if bus.rom().contains(addr) {
        bus.rom().read32(addr)
    } else if bus.xip().contains(addr) {
        bus.xip().read32(addr)
    } else if bus.sram().contains(addr) {
        bus.sram().read32(addr)
    } else {
        None
    }
}

fn valid_table(bus: &ArbitratedBus, vtor: u32) -> Option<VectorTable> {
    let sp = read_word(bus, vtor)?;
    let reset = read_word(bus, vtor.checked_add(4)?)?;
    let entry = reset & !1;
    if !(0x2000_0000..=0x2004_2000).contains(&sp)
        || reset & 1 == 0
        || !(bus.rom().contains(entry) || bus.xip().contains(entry) || bus.sram().contains(entry))
    {
        return None;
    }
    Some(VectorTable {
        vtor,
        initial_sp: sp,
        entry_point: entry,
    })
}

/// Select an RP2040 reset table after the image has been loaded into memory.
/// A valid boot2 CRC identifies the standard image convention where boot2 sets
/// VTOR to XIP base + 256; the CRC alone does not prove that boot2 does so.
/// `image_has_boot2_region` says whether the image just loaded supplied the
/// 256 bytes at the XIP base, so bytes left by an earlier load are never
/// taken for this image's boot2.
pub fn select_vector_table(
    bus: &ArbitratedBus,
    image_has_boot2_region: bool,
    fallback_candidates: &[u32],
) -> Result<VectorTable, String> {
    let mut boot2 = [0u8; 256];
    let boot2_present = image_has_boot2_region
        && boot2.iter_mut().enumerate().all(|(i, byte)| {
            if let Some(value) = bus.xip().read8(XIP_BASE + i as u32) {
                *byte = value;
                true
            } else {
                false
            }
        })
        && has_valid_boot2(&boot2);

    if boot2_present {
        return valid_table(bus, XIP_BASE + 256)
            .ok_or_else(|| "invalid RP2040 vector table after boot2 at 0x10000100".to_string());
    }
    fallback_candidates
        .iter()
        .find_map(|&vtor| valid_table(bus, vtor))
        .ok_or_else(|| "could not find valid RP2040 vector table in loaded image".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_mpeg2_known_answer() {
        assert_eq!(boot2_crc32(b"123456789"), 0x0376_e6e7);
    }

    #[test]
    fn boot2_crc_accepts_block_and_rejects_corruption_or_zeroes() {
        let mut block = [0x5a; 256];
        let crc = boot2_crc32(&block[..252]);
        block[252..].copy_from_slice(&crc.to_le_bytes());
        assert!(has_valid_boot2(&block));
        block[17] ^= 1;
        assert!(!has_valid_boot2(&block));
        assert!(!has_valid_boot2(&[0; 256]));
    }
}
