/// RP2040 §2.1.4 and RP2350 §2.1.5. Pass the zero-fill offset only on RP2350.
#[inline]
pub fn io_data(zero_fill_offset: u32, value: u32, width: u32) -> u32 {
    if width == 4 {
        return value;
    }
    if zero_fill_offset & 0x4000 != 0 {
        return (value & (u32::MAX >> (32 - width * 8))) << ((zero_fill_offset & 3) * 8);
    }
    if width == 1 {
        u32::from_le_bytes([value as u8; 4])
    } else {
        u32::from(value as u16) * 0x0001_0001
    }
}

/// Write operation kind for peripheral register access.
/// RP2040 peripherals support atomic XOR/SET/CLR aliases at address offsets
/// +0x1000/+0x2000/+0x3000 (datasheet §2.1.2; pico-sdk REG_ALIAS_{XOR,SET,CLR}_BITS).
/// The bus strips the alias bits from the address and passes the write kind to
/// the peripheral, which handles the semantics itself. This avoids bus-level
/// read-modify-write that would break FIFO, W1C, and other side-effect registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteKind {
    /// Normal write (overwrite the register value).
    Normal,
    /// Atomic SET: value bits that are 1 set the corresponding register bits.
    Set,
    /// Atomic CLR: value bits that are 1 clear the corresponding register bits.
    Clr,
    /// Atomic XOR: value bits that are 1 toggle the corresponding register bits.
    Xor,
}

impl WriteKind {
    /// Decode write kind from the RP2040 APB alias offset.
    /// Returns `(WriteKind, base_address)` where base_address has alias bits stripped.
    pub fn from_apb_address(address: u32) -> (WriteKind, u32) {
        let alias = address & 0x3000;
        let base = address & !0x3000;
        let kind = match alias {
            0x0000 => WriteKind::Normal,
            0x1000 => WriteKind::Xor,
            0x2000 => WriteKind::Set,
            0x3000 => WriteKind::Clr,
            _ => unreachable!(),
        };
        (kind, base)
    }

    /// Apply this write kind to a current register value.
    /// Convenience for simple register-style peripherals (not suitable for FIFO/W1C).
    pub fn apply(self, current: u32, value: u32) -> u32 {
        match self {
            WriteKind::Normal => value,
            WriteKind::Set => current | value,
            WriteKind::Clr => current & !value,
            WriteKind::Xor => current ^ value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_apb_address_normal() {
        let (kind, base) = WriteKind::from_apb_address(0x40034000);
        assert_eq!(kind, WriteKind::Normal);
        assert_eq!(base, 0x40034000);
    }

    #[test]
    fn from_apb_address_xor() {
        let (kind, base) = WriteKind::from_apb_address(0x40035000);
        assert_eq!(kind, WriteKind::Xor);
        assert_eq!(base, 0x40034000);
    }

    #[test]
    fn from_apb_address_set() {
        let (kind, base) = WriteKind::from_apb_address(0x40036000);
        assert_eq!(kind, WriteKind::Set);
        assert_eq!(base, 0x40034000);
    }

    #[test]
    fn from_apb_address_clr() {
        let (kind, base) = WriteKind::from_apb_address(0x40037000);
        assert_eq!(kind, WriteKind::Clr);
        assert_eq!(base, 0x40034000);
    }

    #[test]
    fn from_apb_address_with_register_offset() {
        let (kind, base) = WriteKind::from_apb_address(0x40036024);
        assert_eq!(kind, WriteKind::Set);
        assert_eq!(base, 0x40034024);
    }

    #[test]
    fn apply_normal() {
        assert_eq!(WriteKind::Normal.apply(0xFF00, 0x1234), 0x1234);
    }

    #[test]
    fn apply_set() {
        assert_eq!(WriteKind::Set.apply(0xFF00, 0x00FF), 0xFFFF);
    }

    #[test]
    fn apply_clr() {
        assert_eq!(WriteKind::Clr.apply(0xFFFF, 0x00FF), 0xFF00);
    }

    #[test]
    fn apply_xor() {
        assert_eq!(WriteKind::Xor.apply(0xFF00, 0xFFFF), 0x00FF);
    }
}
