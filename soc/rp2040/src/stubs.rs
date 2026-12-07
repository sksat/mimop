/// Peripheral stubs for SDK-critical peripherals.
///
/// These provide enough behavior for `gpio_init()`, `clocks_init()`,
/// `stdio_init_all()` etc. to complete without hanging.
use std::collections::HashMap;

/// Generic stub peripheral that reads back written values.
/// Specific registers can have hardcoded values that override writes.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct StubPeripheral {
    base: u32,
    size: u32,
    #[serde(with = "essiun_core::state::sorted_u32_map")]
    registers: HashMap<u32, u32>,
    #[serde(with = "essiun_core::state::sorted_u32_map")]
    hardcoded: HashMap<u32, u32>,
    /// Silent mode: read always returns 0, writes are discarded.
    /// Used for peripherals where firmware may probe but no readback is needed.
    silent: bool,
}

impl StubPeripheral {
    /// Mounted stub geometry is fixed by the SoC address map.
    pub fn geometry(&self) -> (u32, u32) {
        (self.base, self.size)
    }

    pub fn new(base: u32, size: u32) -> Self {
        Self {
            base,
            size,
            registers: HashMap::new(),
            hardcoded: HashMap::new(),
            silent: false,
        }
    }

    /// Create a silent stub: read → 0, write → nop (no state stored).
    /// For peripherals like SSI or USB controller where firmware may probe
    /// registers but correct readback is not needed.
    pub fn new_silent(base: u32, size: u32) -> Self {
        Self {
            base,
            size,
            registers: HashMap::new(),
            hardcoded: HashMap::new(),
            silent: true,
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
        if self.silent {
            return 0;
        }
        let offset = address - self.base;
        if let Some(&value) = self.hardcoded.get(&offset) {
            return value;
        }
        self.registers.get(&offset).copied().unwrap_or(0)
    }

    pub fn write(&mut self, address: u32, value: u32) {
        if self.silent {
            return;
        }
        let offset = address - self.base;
        // Don't overwrite hardcoded values
        if !self.hardcoded.contains_key(&offset) {
            self.registers.insert(offset, value);
        }
    }
}

/// IO_BANK0 peripheral (0x40014000).
///
/// Upgraded from a generic stub to track FUNCSEL per pin for GPIO merge.
/// Non-FUNCSEL registers still use readback stub behavior.
///
/// Register layout per GPIO pin (30 pins, stride 8):
/// - GPIOx_STATUS (offset 0x000 + pin*8): read-only status (stubbed as 0)
/// - GPIOx_CTRL   (offset 0x004 + pin*8): FUNCSEL in `bits[4:0]`
///
pub use essiun_rp_common::io_bank::IoBank0;

/// Create the PADS_BANK0 stub (0x4001C000).
/// Pad config registers accept writes and read back.
pub fn pads_bank0_stub() -> StubPeripheral {
    StubPeripheral::new(0x4001C000, 0x1000)
}

/// Create the ROSC stub (0x40060000).
/// Accept writes, read back written values.
pub fn rosc_stub() -> StubPeripheral {
    StubPeripheral::new(0x40060000, 0x1000)
}

/// SSI stub (0x18000000, XIP SSI / QSPI flash controller).
/// Silent: read → 0, write → nop. Flash erase/program deferred.
pub fn ssi_stub() -> StubPeripheral {
    StubPeripheral::new_silent(0x18000000, 0x1000)
}

/// USB DPRAM stub (0x50100000, 4KB).
/// Normal readback memory — firmware writes endpoint descriptors/buffers here.
pub fn usb_dpram_stub() -> StubPeripheral {
    StubPeripheral::new(0x50100000, 0x1000)
}

/// USB controller registers stub (USBCTRL_REGS at 0x50110000, 16KB).
/// Silent: read → 0, write → nop. USB protocol deferred.
pub fn usb_ctrl_regs_stub() -> StubPeripheral {
    StubPeripheral::new_silent(0x50110000, 0x4000)
}

/// Create all SDK-critical stubs (excluding CLOCKS and IO_BANK0, which have dedicated types).
pub fn create_all_stubs() -> Vec<StubPeripheral> {
    vec![
        pads_bank0_stub(),
        rosc_stub(),
        ssi_stub(),
        usb_dpram_stub(),
        usb_ctrl_regs_stub(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_check() {
        let stub = pads_bank0_stub();
        assert!(stub.contains(0x4001C000));
        assert!(stub.contains(0x4001CFFF));
        assert!(!stub.contains(0x4001D000));
        assert!(!stub.contains(0x40000000));
    }

    #[test]
    fn create_all_stubs_has_expected_count() {
        let stubs = create_all_stubs();
        assert_eq!(stubs.len(), 5);
    }

    #[test]
    fn ssi_stub_silent_read_zero() {
        let stub = ssi_stub();
        assert!(stub.contains(0x18000000));
        assert_eq!(stub.read(0x18000000), 0);
        assert_eq!(stub.read(0x18000004), 0);
    }

    #[test]
    fn ssi_stub_silent_write_nop() {
        let mut stub = ssi_stub();
        stub.write(0x18000000, 0xDEADBEEF);
        assert_eq!(
            stub.read(0x18000000),
            0,
            "silent stub should not store writes"
        );
    }

    #[test]
    fn usb_dpram_stub_readback() {
        let mut stub = usb_dpram_stub();
        assert!(stub.contains(0x50100000));
        assert!(stub.contains(0x50100FFF));
        assert!(!stub.contains(0x50101000));
        // DPRAM is normal readback memory (endpoint descriptors/buffers)
        stub.write(0x50100000, 0x12345678);
        assert_eq!(stub.read(0x50100000), 0x12345678);
    }

    #[test]
    fn usb_ctrl_regs_stub_silent() {
        let mut stub = usb_ctrl_regs_stub();
        assert!(stub.contains(0x50110000));
        assert!(stub.contains(0x50113FFF));
        assert!(!stub.contains(0x50114000));
        stub.write(0x50110000, 0xDEADBEEF);
        assert_eq!(stub.read(0x50110000), 0, "USBCTRL_REGS should be silent");
    }
}
