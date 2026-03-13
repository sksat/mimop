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
    /// Silent mode: read always returns 0, writes are discarded.
    /// Used for peripherals where firmware may probe but no readback is needed.
    silent: bool,
}

impl StubPeripheral {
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

/// Create the RESETS stub (0x4000C000).
/// RESET_DONE (offset 0x08) must read all-ones.
pub fn resets_stub() -> StubPeripheral {
    let mut stub = StubPeripheral::new(0x4000C000, 0x1000);
    stub.set_hardcoded(0x08, 0xFFFFFFFF); // RESET_DONE = all peripherals out of reset
    stub
}

/// IO_BANK0 peripheral (0x40014000).
///
/// Upgraded from a generic stub to track FUNCSEL per pin for GPIO merge.
/// Non-FUNCSEL registers still use readback stub behavior.
///
/// Register layout per GPIO pin (30 pins, stride 8):
/// - GPIOx_STATUS (offset 0x000 + pin*8): read-only status (stubbed as 0)
/// - GPIOx_CTRL   (offset 0x004 + pin*8): FUNCSEL in bits[4:0]
///
/// FUNCSEL values used by Phase C:
/// - 5 = SIO (default after reset)
/// - 6 = PIO0
/// - 7 = PIO1
#[derive(Debug, Clone)]
pub struct IoBank0 {
    /// FUNCSEL per pin (30 pins). Default is 0x1F (NULL function at reset).
    funcsel: [u8; 30],
    /// Generic readback for non-FUNCSEL registers.
    registers: HashMap<u32, u32>,
}

impl Default for IoBank0 {
    fn default() -> Self {
        Self::new()
    }
}

impl IoBank0 {
    pub fn new() -> Self {
        // RP2040 reset value: FUNCSEL = 0x1F (null) for all pins.
        // Pre-populate GPIOx_CTRL registers so read-modify-write sees correct reset state.
        let mut registers = HashMap::new();
        for pin in 0..30u32 {
            let ctrl_offset = 0x004 + pin * 8;
            registers.insert(ctrl_offset, 0x1F);
        }
        Self {
            funcsel: [0x1F; 30],
            registers,
        }
    }

    pub fn contains(&self, address: u32) -> bool {
        (0x40014000..0x40015000).contains(&address)
    }

    pub fn read(&self, address: u32) -> u32 {
        let offset = address - 0x40014000;
        // GPIOx_STATUS registers: return 0 (read-only hardware status)
        if offset < 30 * 8 && offset.is_multiple_of(8) {
            return 0;
        }
        // All other registers (including GPIOx_CTRL) stored in map
        self.registers.get(&offset).copied().unwrap_or(0)
    }

    pub fn write(&mut self, address: u32, value: u32) {
        let offset = address - 0x40014000;
        // GPIOx_CTRL registers: store full value, also extract FUNCSEL (bits[4:0])
        if (0x004..0x004 + 30 * 8).contains(&offset) && (offset - 0x004).is_multiple_of(8) {
            let pin = ((offset - 0x004) / 8) as usize;
            self.funcsel[pin] = (value & 0x1F) as u8;
        }
        self.registers.insert(offset, value);
    }

    /// Get FUNCSEL for a specific pin (0-29).
    pub fn funcsel(&self, pin: usize) -> u8 {
        if pin < 30 { self.funcsel[pin] } else { 0x1F }
    }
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

impl Default for ClocksStub {
    fn default() -> Self {
        Self::new()
    }
}

impl ClocksStub {
    pub fn new() -> Self {
        Self {
            registers: HashMap::new(),
        }
    }

    pub fn contains(&self, address: u32) -> bool {
        (0x40008000..0x40009000).contains(&address)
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
        resets_stub(),
        pads_bank0_stub(),
        pll_sys_stub(),
        pll_usb_stub(),
        xosc_stub(),
        rosc_stub(),
        watchdog_stub(),
        ssi_stub(),
        usb_dpram_stub(),
        usb_ctrl_regs_stub(),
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
    fn io_bank0_funcsel() {
        let mut bank = IoBank0::new();
        // Default is 0x1F (null function)
        assert_eq!(bank.funcsel(0), 0x1F);
        // Write GPIO0_CTRL = SIO function (5)
        bank.write(0x40014004, 0x05);
        assert_eq!(bank.funcsel(0), 5);
        assert_eq!(bank.read(0x40014004), 0x05);
        // Write GPIO1_CTRL = PIO0 (6)
        bank.write(0x4001400C, 0x06);
        assert_eq!(bank.funcsel(1), 6);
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
        assert_eq!(stubs.len(), 10); // CLOCKS and IO_BANK0 are separate types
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
