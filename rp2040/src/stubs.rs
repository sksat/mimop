/// Peripheral stubs for SDK-critical peripherals.
///
/// These provide enough behavior for `gpio_init()`, `clocks_init()`,
/// `stdio_init_all()` etc. to complete without hanging.

use std::collections::HashMap;

/// Generic stub peripheral that reads back written values.
/// Specific registers can have hardcoded values that override writes.
#[derive(Debug, Clone)]
pub struct StubPeripheral {
    base: u32,
    size: u32,
    registers: HashMap<u32, u32>,
    hardcoded: HashMap<u32, u32>,
}

impl StubPeripheral {
    pub fn new(base: u32, size: u32) -> Self {
        Self {
            base,
            size,
            registers: HashMap::new(),
            hardcoded: HashMap::new(),
        }
    }

    /// Set a hardcoded read value for a register offset.
    /// This value is always returned on read, regardless of writes.
    pub fn set_hardcoded(&mut self, offset: u32, value: u32) -> &mut Self {
        self.hardcoded.insert(offset, value);
        self
    }

    pub fn contains(&self, address: u32) -> bool {
        address >= self.base && address < self.base + self.size
    }

    pub fn read(&self, address: u32) -> u32 {
        let offset = address - self.base;
        if let Some(&value) = self.hardcoded.get(&offset) {
            return value;
        }
        self.registers.get(&offset).copied().unwrap_or(0)
    }

    pub fn write(&mut self, address: u32, value: u32) {
        let offset = address - self.base;
        // Don't overwrite hardcoded values
        if !self.hardcoded.contains_key(&offset) {
            self.registers.insert(offset, value);
        }
    }
}

/// Create the RESETS stub (0x4000C000).
/// RESET_DONE (offset 0x08) must read all-ones.
pub fn resets_stub() -> StubPeripheral {
    let mut stub = StubPeripheral::new(0x4000C000, 0x1000);
    stub.set_hardcoded(0x08, 0xFFFFFFFF); // RESET_DONE = all peripherals out of reset
    stub
}

/// Create the IO_BANK0 stub (0x40014000).
/// Function select registers accept writes and read back.
pub fn io_bank0_stub() -> StubPeripheral {
    StubPeripheral::new(0x40014000, 0x1000)
}

/// Create the PADS_BANK0 stub (0x4001C000).
/// Pad config registers accept writes and read back.
pub fn pads_bank0_stub() -> StubPeripheral {
    StubPeripheral::new(0x4001C000, 0x1000)
}

/// Create the PLL_SYS stub (0x40028000).
/// CS.LOCK (bit 31) must read 1.
pub fn pll_sys_stub() -> StubPeripheral {
    let mut stub = StubPeripheral::new(0x40028000, 0x1000);
    stub.set_hardcoded(0x00, 1 << 31); // CS: LOCK bit
    stub
}

/// Create the PLL_USB stub (0x4002C000).
/// CS.LOCK (bit 31) must read 1.
pub fn pll_usb_stub() -> StubPeripheral {
    let mut stub = StubPeripheral::new(0x4002C000, 0x1000);
    stub.set_hardcoded(0x00, 1 << 31); // CS: LOCK bit
    stub
}

/// Create the CLOCKS stub (0x40008000).
/// Accept writes, read back written values.
pub fn clocks_stub() -> StubPeripheral {
    StubPeripheral::new(0x40008000, 0x1000)
}

/// Create the XOSC stub (0x40024000).
/// STATUS.STABLE (bit 31) must read 1.
pub fn xosc_stub() -> StubPeripheral {
    let mut stub = StubPeripheral::new(0x40024000, 0x1000);
    stub.set_hardcoded(0x04, 1 << 31); // STATUS: STABLE bit
    stub
}

/// Create the ROSC stub (0x40060000).
/// Accept writes, read back written values.
pub fn rosc_stub() -> StubPeripheral {
    StubPeripheral::new(0x40060000, 0x1000)
}

/// Create the WATCHDOG stub (0x40058000).
/// Accept writes (SDK `watchdog_start_tick()`).
pub fn watchdog_stub() -> StubPeripheral {
    StubPeripheral::new(0x40058000, 0x1000)
}

/// Create all SDK-critical stubs.
pub fn create_all_stubs() -> Vec<StubPeripheral> {
    vec![
        resets_stub(),
        io_bank0_stub(),
        pads_bank0_stub(),
        pll_sys_stub(),
        pll_usb_stub(),
        clocks_stub(),
        xosc_stub(),
        rosc_stub(),
        watchdog_stub(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resets_reset_done_all_ones() {
        let stub = resets_stub();
        assert_eq!(stub.read(0x4000C008), 0xFFFFFFFF);
    }

    #[test]
    fn pll_sys_lock_bit() {
        let stub = pll_sys_stub();
        assert_eq!(stub.read(0x40028000) >> 31, 1);
    }

    #[test]
    fn pll_usb_lock_bit() {
        let stub = pll_usb_stub();
        assert_eq!(stub.read(0x4002C000) >> 31, 1);
    }

    #[test]
    fn xosc_stable_bit() {
        let stub = xosc_stub();
        assert_eq!(stub.read(0x40024004) >> 31, 1);
    }

    #[test]
    fn io_bank0_write_readback() {
        let mut stub = io_bank0_stub();
        stub.write(0x40014004, 0x05); // GPIO0_CTRL = SIO function
        assert_eq!(stub.read(0x40014004), 0x05);
    }

    #[test]
    fn hardcoded_values_survive_writes() {
        let mut stub = resets_stub();
        stub.write(0x4000C008, 0); // try to clear RESET_DONE
        assert_eq!(stub.read(0x4000C008), 0xFFFFFFFF); // still all-ones
    }

    #[test]
    fn contains_check() {
        let stub = resets_stub();
        assert!(stub.contains(0x4000C000));
        assert!(stub.contains(0x4000CFFF));
        assert!(!stub.contains(0x4000D000));
        assert!(!stub.contains(0x40000000));
    }

    #[test]
    fn create_all_stubs_has_expected_count() {
        let stubs = create_all_stubs();
        assert_eq!(stubs.len(), 9);
    }

    #[test]
    fn unwritten_register_reads_zero() {
        let stub = clocks_stub();
        assert_eq!(stub.read(0x40008000), 0);
    }
}
