// RM0433 §§61.1–61.3 pp.3276–3278. Fixed die (0x12, 0x23), wafer 7, lot WESS001.
pub(super) fn read(part: crate::Part, address: u32, len: usize) -> Option<&'static [u8]> {
    const FLASH_KIB: [u8; 4] = (super::m::FLASH_SIZE / 1024).to_le_bytes();
    const H753: [u8; 4] = u32::from_be_bytes(*b"H753").to_le_bytes();
    const H743: [u8; 4] = u32::from_be_bytes(*b"H743").to_le_bytes();
    let (base, bytes): (_, &[u8]) = match address {
        0x1ff1_e800..=0x1ff1_e80b => (0x1ff1_e800, b"\x12\0\x23\0\x07WESS001"),
        0x1ff1_e880..=0x1ff1_e883 => (0x1ff1_e880, &FLASH_KIB),
        0x1ff1_e8c0..=0x1ff1_e8c3 => (
            0x1ff1_e8c0,
            if part == crate::Part::H753 {
                &H753
            } else {
                &H743
            },
        ),
        _ => return None,
    };
    bytes.get((address - base) as usize..)?.get(..len)
}

impl super::Stm32h743Bus {
    /// Separate from the memory `peek`, which every instruction fetch goes through.
    pub(crate) fn peek_signature(&self, address: u32, width: usize) -> Option<u32> {
        (1..=4)
            .contains(&width)
            .then(|| read(self.part(), address, width))?
            .map(|bytes| super::read_bytes(bytes, 0, width))
    }
}
