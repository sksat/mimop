/// Width of a bus access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessWidth {
    Byte,     // 8-bit
    HalfWord, // 16-bit
    Word,     // 32-bit
}

/// Write operation kind for peripheral register access.
/// RP2040 APB peripherals support atomic SET/CLR/XOR aliases at address offsets
/// +0x1000/+0x2000/+0x3000. The bus strips the alias bits from the address and
/// passes the write kind to the peripheral, which handles the semantics itself.
/// This avoids bus-level read-modify-write that would break FIFO, W1C, and
/// other side-effect registers.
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
            0x1000 => WriteKind::Set,
            0x2000 => WriteKind::Clr,
            0x3000 => WriteKind::Xor,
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

/// Error from a bus access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BusError {
    Unmapped { address: u32 },
    Alignment { address: u32, width: AccessWidth },
    ReadOnly { address: u32 },
}

/// Core bus access abstraction, generic over access context.
/// `Ctx` is SoC-specific (e.g., RP2040 provides MasterId).
pub trait BusAccessor<Ctx> {
    fn read8(&mut self, ctx: &Ctx, address: u32) -> Result<u8, BusError>;
    fn read16(&mut self, ctx: &Ctx, address: u32) -> Result<u16, BusError>;
    fn read32(&mut self, ctx: &Ctx, address: u32) -> Result<u32, BusError>;

    fn write8(&mut self, ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError>;
    fn write16(&mut self, ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError>;
    fn write32(&mut self, ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError>;
}

/// Record of a single bus access (for test assertions).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusAccess {
    pub kind: BusAccessKind,
    pub address: u32,
    pub width: AccessWidth,
    pub value: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusAccessKind {
    Read,
    Write,
}

/// Simple mock bus for testing. Backed by a flat `Vec<u8>` with a base address.
/// Context type is generic — MockBus accepts any context.
pub struct MockBus {
    memory: Vec<u8>,
    base_address: u32,
    log: Vec<BusAccess>,
}

impl MockBus {
    pub fn new(base_address: u32, size: usize) -> Self {
        Self {
            memory: vec![0; size],
            base_address,
            log: Vec::new(),
        }
    }

    /// Load data at an absolute address (for test setup).
    pub fn load(&mut self, address: u32, data: &[u8]) {
        let offset = (address - self.base_address) as usize;
        self.memory[offset..offset + data.len()].copy_from_slice(data);
    }

    /// Read raw bytes at an absolute address (for test verification).
    pub fn peek(&self, address: u32, len: usize) -> &[u8] {
        let offset = (address - self.base_address) as usize;
        &self.memory[offset..offset + len]
    }

    /// Get the access log for assertions.
    pub fn access_log(&self) -> &[BusAccess] {
        &self.log
    }

    /// Clear the access log.
    pub fn clear_log(&mut self) {
        self.log.clear();
    }

    fn offset(&self, address: u32) -> Result<usize, BusError> {
        let offset = address.wrapping_sub(self.base_address) as usize;
        if offset < self.memory.len() {
            Ok(offset)
        } else {
            Err(BusError::Unmapped { address })
        }
    }

    fn check_alignment(address: u32, width: AccessWidth) -> Result<(), BusError> {
        let align = match width {
            AccessWidth::Byte => 1,
            AccessWidth::HalfWord => 2,
            AccessWidth::Word => 4,
        };
        if !address.is_multiple_of(align) {
            Err(BusError::Alignment { address, width })
        } else {
            Ok(())
        }
    }
}

/// MockBus accepts any context type — it ignores the context.
impl<Ctx> BusAccessor<Ctx> for MockBus {
    fn read8(&mut self, _ctx: &Ctx, address: u32) -> Result<u8, BusError> {
        let offset = self.offset(address)?;
        let value = self.memory[offset];
        self.log.push(BusAccess {
            kind: BusAccessKind::Read,
            address,
            width: AccessWidth::Byte,
            value: value as u32,
        });
        Ok(value)
    }

    fn read16(&mut self, _ctx: &Ctx, address: u32) -> Result<u16, BusError> {
        Self::check_alignment(address, AccessWidth::HalfWord)?;
        let offset = self.offset(address)?;
        // Also check the last byte is in range
        if offset + 1 >= self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        let value = u16::from_le_bytes([self.memory[offset], self.memory[offset + 1]]);
        self.log.push(BusAccess {
            kind: BusAccessKind::Read,
            address,
            width: AccessWidth::HalfWord,
            value: value as u32,
        });
        Ok(value)
    }

    fn read32(&mut self, _ctx: &Ctx, address: u32) -> Result<u32, BusError> {
        Self::check_alignment(address, AccessWidth::Word)?;
        let offset = self.offset(address)?;
        if offset + 3 >= self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        let value = u32::from_le_bytes([
            self.memory[offset],
            self.memory[offset + 1],
            self.memory[offset + 2],
            self.memory[offset + 3],
        ]);
        self.log.push(BusAccess {
            kind: BusAccessKind::Read,
            address,
            width: AccessWidth::Word,
            value,
        });
        Ok(value)
    }

    fn write8(&mut self, _ctx: &Ctx, address: u32, value: u8) -> Result<(), BusError> {
        let offset = self.offset(address)?;
        self.memory[offset] = value;
        self.log.push(BusAccess {
            kind: BusAccessKind::Write,
            address,
            width: AccessWidth::Byte,
            value: value as u32,
        });
        Ok(())
    }

    fn write16(&mut self, _ctx: &Ctx, address: u32, value: u16) -> Result<(), BusError> {
        Self::check_alignment(address, AccessWidth::HalfWord)?;
        let offset = self.offset(address)?;
        if offset + 1 >= self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        let bytes = value.to_le_bytes();
        self.memory[offset] = bytes[0];
        self.memory[offset + 1] = bytes[1];
        self.log.push(BusAccess {
            kind: BusAccessKind::Write,
            address,
            width: AccessWidth::HalfWord,
            value: value as u32,
        });
        Ok(())
    }

    fn write32(&mut self, _ctx: &Ctx, address: u32, value: u32) -> Result<(), BusError> {
        Self::check_alignment(address, AccessWidth::Word)?;
        let offset = self.offset(address)?;
        if offset + 3 >= self.memory.len() {
            return Err(BusError::Unmapped { address });
        }
        let bytes = value.to_le_bytes();
        self.memory[offset..offset + 4].copy_from_slice(&bytes);
        self.log.push(BusAccess {
            kind: BusAccessKind::Write,
            address,
            width: AccessWidth::Word,
            value,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x20000000;
    const SIZE: usize = 1024;

    #[test]
    fn read_write_u8_roundtrip() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write8(&(), BASE, 0x42).unwrap();
        assert_eq!(bus.read8(&(), BASE).unwrap(), 0x42);
    }

    #[test]
    fn read_write_u16_roundtrip() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write16(&(), BASE, 0xBEEF).unwrap();
        assert_eq!(bus.read16(&(), BASE).unwrap(), 0xBEEF);
    }

    #[test]
    fn read_write_u32_roundtrip() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write32(&(), BASE, 0xDEADBEEF).unwrap();
        assert_eq!(bus.read32(&(), BASE).unwrap(), 0xDEADBEEF);
    }

    #[test]
    fn little_endian_storage() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write32(&(), BASE, 0x04030201).unwrap();
        assert_eq!(bus.peek(BASE, 4), &[0x01, 0x02, 0x03, 0x04]);
    }

    #[test]
    fn unmapped_access() {
        let mut bus = MockBus::new(BASE, SIZE);
        let result = bus.read8(&(), 0x10000000);
        assert!(matches!(result, Err(BusError::Unmapped { .. })));
    }

    #[test]
    fn alignment_error_u16() {
        let mut bus = MockBus::new(BASE, SIZE);
        let result = bus.read16(&(), BASE + 1);
        assert!(matches!(result, Err(BusError::Alignment { .. })));
    }

    #[test]
    fn alignment_error_u32() {
        let mut bus = MockBus::new(BASE, SIZE);
        let result = bus.read32(&(), BASE + 2);
        assert!(matches!(result, Err(BusError::Alignment { .. })));
    }

    #[test]
    fn access_log_records_operations() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.write8(&(), BASE, 0x42).unwrap();
        bus.read8(&(), BASE).unwrap();

        let log = bus.access_log();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].kind, BusAccessKind::Write);
        assert_eq!(log[0].value, 0x42);
        assert_eq!(log[1].kind, BusAccessKind::Read);
        assert_eq!(log[1].value, 0x42);
    }

    #[test]
    fn load_and_peek() {
        let mut bus = MockBus::new(BASE, SIZE);
        bus.load(BASE + 10, &[0xAA, 0xBB, 0xCC]);
        assert_eq!(bus.peek(BASE + 10, 3), &[0xAA, 0xBB, 0xCC]);
    }
}

#[cfg(test)]
mod write_kind_tests {
    use super::*;

    #[test]
    fn from_apb_address_normal() {
        let (kind, base) = WriteKind::from_apb_address(0x40034000);
        assert_eq!(kind, WriteKind::Normal);
        assert_eq!(base, 0x40034000);
    }

    #[test]
    fn from_apb_address_set() {
        let (kind, base) = WriteKind::from_apb_address(0x40035000);
        assert_eq!(kind, WriteKind::Set);
        assert_eq!(base, 0x40034000);
    }

    #[test]
    fn from_apb_address_clr() {
        let (kind, base) = WriteKind::from_apb_address(0x40036000);
        assert_eq!(kind, WriteKind::Clr);
        assert_eq!(base, 0x40034000);
    }

    #[test]
    fn from_apb_address_xor() {
        let (kind, base) = WriteKind::from_apb_address(0x40037000);
        assert_eq!(kind, WriteKind::Xor);
        assert_eq!(base, 0x40034000);
    }

    #[test]
    fn from_apb_address_with_register_offset() {
        let (kind, base) = WriteKind::from_apb_address(0x40035024);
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

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    const BASE: u32 = 0x20000000;
    const SIZE: usize = 256;

    proptest! {
        #[test]
        fn write_read_u8_consistent(offset in 0u32..256, value in any::<u8>()) {
            let mut bus = MockBus::new(BASE, SIZE);
            bus.write8(&(), BASE + offset, value).unwrap();
            prop_assert_eq!(bus.read8(&(), BASE + offset).unwrap(), value);
        }

        #[test]
        fn write_read_u16_consistent(offset in (0u32..128).prop_map(|x| x * 2), value in any::<u16>()) {
            let mut bus = MockBus::new(BASE, SIZE);
            bus.write16(&(), BASE + offset, value).unwrap();
            prop_assert_eq!(bus.read16(&(), BASE + offset).unwrap(), value);
        }

        #[test]
        fn write_read_u32_consistent(offset in (0u32..63).prop_map(|x| x * 4), value in any::<u32>()) {
            let mut bus = MockBus::new(BASE, SIZE);
            bus.write32(&(), BASE + offset, value).unwrap();
            prop_assert_eq!(bus.read32(&(), BASE + offset).unwrap(), value);
        }
    }
}
