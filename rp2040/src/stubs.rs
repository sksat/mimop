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

/// CLOCKS peripheral stub (0x40008000).
///
/// Each clock has a 12-byte register group: CTRL, DIV, SELECTED.
/// When CTRL.SRC is written, SELECTED updates to `1 << src` to indicate
/// the new source is active (instant switching, no glitch-free mux delay).
#[derive(Debug, Clone)]
pub struct ClocksStub {
    registers: HashMap<u32, u32>,
}

/// Offsets of each clock's register group within the CLOCKS block.
const CLK_GROUP_OFFSETS: &[u32] = &[
    0x00, // CLK_GPOUT0
    0x0C, // CLK_GPOUT1
    0x18, // CLK_GPOUT2
    0x24, // CLK_GPOUT3
    0x30, // CLK_REF
    0x3C, // CLK_SYS
    0x48, // CLK_PERI
    0x54, // CLK_USB
    0x60, // CLK_ADC
    0x6C, // CLK_RTC
];

impl ClocksStub {
    pub fn new() -> Self {
        Self { registers: HashMap::new() }
    }

    pub fn contains(&self, address: u32) -> bool {
        address >= 0x40008000 && address < 0x40009000
    }

    pub fn read(&self, address: u32) -> u32 {
        let offset = address - 0x40008000;
        // Check if this is a _SELECTED register (CTRL+8 within each group)
        for &group in CLK_GROUP_OFFSETS {
            if offset == group + 8 {
                // Derive from CTRL.SRC (bits [1:0])
                let ctrl = self.registers.get(&group).copied().unwrap_or(0);
                let src = ctrl & 0x03;
                return 1 << src;
            }
        }
        self.registers.get(&offset).copied().unwrap_or(0)
    }

    pub fn write(&mut self, address: u32, value: u32) {
        let offset = address - 0x40008000;
        self.registers.insert(offset, value);
    }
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

/// Create all SDK-critical stubs (excluding CLOCKS, which needs ClocksStub).
pub fn create_all_stubs() -> Vec<StubPeripheral> {
    vec![
        resets_stub(),
        io_bank0_stub(),
        pads_bank0_stub(),
        pll_sys_stub(),
        pll_usb_stub(),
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
        assert_eq!(stubs.len(), 8); // CLOCKS is separate (ClocksStub)
    }

    #[test]
    fn clocks_selected_default_source() {
        let clocks = ClocksStub::new();
        // Default: CTRL.SRC = 0, so SELECTED = 1 << 0 = 1
        assert_eq!(clocks.read(0x40008038), 1, "CLK_REF_SELECTED default");
        assert_eq!(clocks.read(0x40008044), 1, "CLK_SYS_SELECTED default");
    }

    #[test]
    fn clocks_selected_tracks_ctrl_src() {
        let mut clocks = ClocksStub::new();
        // Write CLK_REF_CTRL (0x30) with SRC=2 (XOSC)
        clocks.write(0x40008030, 0x02);
        // CLK_REF_SELECTED (0x38) should be 1 << 2 = 4
        assert_eq!(clocks.read(0x40008038), 4, "CLK_REF_SELECTED after SRC=2");
    }

    #[test]
    fn clocks_unwritten_register_reads_zero() {
        let clocks = ClocksStub::new();
        assert_eq!(clocks.read(0x40008000), 0);
    }
}
