// RM0433 §§61.1–61.3 pp.3276–3278. Fixed die (0x12, 0x23), wafer 7, lot WESS001.
pub(super) fn read(address: u32, len: usize) -> Option<&'static [u8]> {
    const FLASH_KIB: [u8; 4] = (super::m::FLASH_SIZE / 1024).to_le_bytes();
    const LINE: [u8; 4] = u32::from_be_bytes(*b"H743").to_le_bytes();
    let (base, bytes): (_, &[u8]) = match address {
        0x1ff1_e800..=0x1ff1_e80b => (0x1ff1_e800, b"\x12\0\x23\0\x07WESS001"),
        0x1ff1_e880..=0x1ff1_e883 => (0x1ff1_e880, &FLASH_KIB),
        0x1ff1_e8c0..=0x1ff1_e8c3 => (0x1ff1_e8c0, &LINE),
        _ => return None,
    };
    bytes.get((address - base) as usize..)?.get(..len)
}

impl super::Stm32h743Bus {
    /// Separate from the memory `peek`, which every instruction fetch goes through.
    pub(crate) fn peek_signature(&self, address: u32, width: usize) -> Option<u32> {
        (1..=4)
            .contains(&width)
            .then(|| read(address, width))?
            .map(|bytes| super::read_bytes(bytes, 0, width))
    }
}
