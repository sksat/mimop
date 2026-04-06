/// Width of a bus access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessWidth {
    Byte,     // 8-bit
    HalfWord, // 16-bit
    Word,     // 32-bit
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

    /// Read a single byte at `address` without logging.
    pub fn peek_u8(&self, address: u32) -> u8 {
        self.peek(address, 1)[0]
    }

    /// Read a little-endian u16 at `address` without logging.
    pub fn peek_u16(&self, address: u32) -> u16 {
        let bytes = self.peek(address, 2);
        u16::from_le_bytes(bytes.try_into().unwrap())
    }

    /// Read a little-endian u32 at `address` without logging. Used by
    /// bus-observing properties (store verification) to inspect memory
    /// state without side-effecting the access log.
    pub fn peek_u32(&self, address: u32) -> u32 {
        let bytes = self.peek(address, 4);
        u32::from_le_bytes(bytes.try_into().unwrap())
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
