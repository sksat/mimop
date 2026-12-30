//! Seeeduino XIAO RP2350 board profile for the mimop RP2350 emulator.
//!
//! Thin board wrapper around `Rp2350System` with XIAO-specific fixed wiring:
//! a single yellow user LED on GP25 (active-low, like every XIAO), an onboard
//! WS2812 "NeoPixel" on GP22 with its power switch on GP23, and the 14-pin
//! XIAO header (D0-D10 + 3V3 / GND / 5V).
//!
//! Pin data follows the Seeed Studio XIAO RP2350 pinout (cross-checked against
//! the TinyGo and NuttX board definitions): D0-D2 are the only analog-capable
//! pins (GPIO26-28 → ADC0-2), and D3 is GPIO5 — this is where the XIAO RP2350
//! diverges from the XIAO RP2040, whose D3 is GPIO29/ADC3.

pub mod state;

pub use mimop_core::time::Tick;
pub use mimop_rp2350 as rp2350;

use mimop_core::board::{
    BoardMeta, BoardSystem, GpioSnapshot, LedStates, LoadResult, PinFunction, PinMapping,
    UartRxAccept,
};
use mimop_rp2350::system::{ArchSel, Rp2350System};

/// User LED (yellow) — GP25, **active-low** (LOW = lit), same convention as
/// the rest of the XIAO family.
const LED_USER_GPIO: u8 = 25;
/// Onboard WS2812 (NeoPixel) data line.
const NEOPIXEL_DATA_GPIO: u8 = 22;
/// Onboard WS2812 power switch (active-high).
const NEOPIXEL_POWER_GPIO: u8 = 23;
const HOST_DRIVE_MASK: u64 = (1u64 << 30) - 1;

/// Board identity, flash size, and 14-pin header map for the Seeeduino XIAO RP2350.
pub struct XiaoRp2350Meta;

impl BoardMeta for XiaoRp2350Meta {
    const NAME: &'static str = "Seeeduino XIAO RP2350";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    /// XIAO RP2350 14-pin header mapping. Physical pins 1-14: D0-D10 (GPIO),
    /// then 3V3, GND, 5V — the same physical layout as the XIAO RP2040, but
    /// with an RP2350-specific GPIO assignment for D3 (GPIO5, no ADC).
    ///
    /// Onboard-only nets (GP25 user LED, GP22/GP23 WS2812) are deliberately
    /// absent: this map describes what a user can wire to.
    const PIN_MAP: &'static [PinMapping] = &[
        PinMapping {
            physical_pin: 1,
            function: PinFunction::GpioAdc(26, 0),
        }, // D0/A0
        PinMapping {
            physical_pin: 2,
            function: PinFunction::GpioAdc(27, 1),
        }, // D1/A1
        PinMapping {
            physical_pin: 3,
            function: PinFunction::GpioAdc(28, 2),
        }, // D2/A2
        PinMapping {
            physical_pin: 4,
            function: PinFunction::Gpio(5),
        }, // D3 (digital only — RP2350 ADC is GPIO26-29)
        PinMapping {
            physical_pin: 5,
            function: PinFunction::Gpio(6),
        }, // D4/SDA
        PinMapping {
            physical_pin: 6,
            function: PinFunction::Gpio(7),
        }, // D5/SCL
        PinMapping {
            physical_pin: 7,
            function: PinFunction::Gpio(0),
        }, // D6/TX
        PinMapping {
            physical_pin: 8,
            function: PinFunction::Gpio(1),
        }, // D7/RX
        PinMapping {
            physical_pin: 9,
            function: PinFunction::Gpio(2),
        }, // D8/SCK
        PinMapping {
            physical_pin: 10,
            function: PinFunction::Gpio(4),
        }, // D9/MISO
        PinMapping {
            physical_pin: 11,
            function: PinFunction::Gpio(3),
        }, // D10/MOSI
        PinMapping {
            physical_pin: 12,
            function: PinFunction::Power3v3,
        },
        PinMapping {
            physical_pin: 13,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 14,
            function: PinFunction::Vbus,
        }, // 5V (USB VBUS)
    ];
}

/// Seeeduino XIAO RP2350 board system.
///
/// Delegates execution to `Rp2350System` (same SoC wrapper as the Pico 2) and
/// adds the XIAO-specific observation surface.
pub struct XiaoRp2350System {
    pub system: Rp2350System,
    host_drive: mimop_core::board_io::GpioDrive,
    host_adc: [Option<u32>; 3],
    firmware_fingerprint: Option<[u8; 32]>,
}

/// Default XIAO RP2350 silicon: RP2350A QFN60, stepping A4.
/// Both boards use RP2350A (RP2350B is QFN80). RP2350 datasheet Appendix C
/// lists A4 ROM and CHIP_ID revision 3; 2024 launch units shipped A2 and can
/// be selected with `--revision a2`. Vendors do not publish per-unit stepping.
pub const DEFAULT_VARIANT: mimop_rp_common::errata::ChipVariant =
    mimop_rp_common::errata::ChipVariant::rp2350_default();

impl XiaoRp2350System {
    /// SHA-256 of the exact firmware image bytes passed to the loader.
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }

    /// Record the firmware image provenance used in a saved-state header.
    pub fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.firmware_fingerprint = fingerprint;
    }

    pub fn with_errata(
        config: mimop_rp_common::errata::ErrataConfig,
    ) -> Result<Self, mimop_rp_common::errata::ErrataError> {
        let system = Rp2350System::with_errata(config)?;
        let mut board = Self::new();
        board.system = system;
        Ok(board)
    }
    pub fn with_boot_mode(mode: mimop_rp2350::bootrom::BootMode) -> Result<Self, String> {
        let mut board = Self::new();
        board.system.set_boot_mode(mode)?;
        Ok(board)
    }

    pub fn new() -> Self {
        Self {
            system: Rp2350System::with_errata(mimop_rp_common::errata::ErrataConfig::new(
                DEFAULT_VARIANT,
            ))
            .expect("board default variant"),
            host_drive: mimop_core::board_io::GpioDrive::default(),
            host_adc: [None; 3],
            firmware_fingerprint: None,
        }
    }

    pub fn with_arch(arch: ArchSel) -> Self {
        Self {
            firmware_fingerprint: None,
            system: Rp2350System::with_arch_and_errata(
                arch,
                mimop_rp_common::errata::ErrataConfig::new(DEFAULT_VARIANT),
            )
            .expect("board default variant"),
            host_drive: mimop_core::board_io::GpioDrive::default(),
            host_adc: [None; 3],
        }
    }

    /// User LED (GP25) state. Active-low: lit when the pin is output-enabled
    /// and driven LOW. A floating (not output-enabled) pin reads as OFF.
    pub fn led_user_on(&self) -> bool {
        let gpio = &self.system.resolved_gpio;
        gpio.pin_oe(LED_USER_GPIO) && !gpio.pin_out(LED_USER_GPIO)
    }

    /// WS2812 power switch (GP23) state. Active-high.
    pub fn neopixel_power_on(&self) -> bool {
        self.system
            .resolved_gpio
            .is_output_high(NEOPIXEL_POWER_GPIO)
    }

    /// WS2812 data line (GP22) level. The serial pixel protocol itself is not
    /// decoded — this is raw line observation, same as the XIAO RP2040.
    pub fn neopixel_data_high(&self) -> bool {
        self.system.resolved_gpio.is_output_high(NEOPIXEL_DATA_GPIO)
    }

    pub fn soc(&self) -> &Rp2350System {
        &self.system
    }

    pub fn soc_mut(&mut self) -> &mut Rp2350System {
        &mut self.system
    }
}

impl Default for XiaoRp2350System {
    fn default() -> Self {
        Self::new()
    }
}

impl mimop_core::board::BoardDebug for XiaoRp2350System {
    fn profile(&self) -> mimop_core::board::Profile<'_> {
        mimop_core::board::Profile::Counters(&self.system.profile)
    }
    fn cpu_registers(&self) -> Box<dyn mimop_core::board::Registers> {
        self.system.cpu_registers()
    }
    fn read_memory(&self, addr: u64, width: mimop_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }
}
impl BoardSystem for XiaoRp2350System {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.system.reset_for_load()?;
        self.system
            .set_gpio_drive(self.host_drive.drive, self.host_drive.level);
        for (channel, millivolts) in self.host_adc.iter().enumerate() {
            if let Some(mv) = millivolts {
                self.system.periph.set_adc_channel_mv(channel, *mv);
            }
        }
        let result = self.system.load_elf(data).map_err(|e| format!("{e}"))?;
        self.firmware_fingerprint = Some(mimop_core::state::firmware_fingerprint(data));
        Ok(LoadResult {
            segments_loaded: result.segments_loaded,
            bytes_loaded: result.bytes_loaded,
            entry_point: result.entry_point,
        })
    }

    fn step_one(&mut self) -> bool {
        self.system.step_one()
    }

    fn step_one_observed(
        &mut self,
        obs: &mut dyn mimop_core::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        Ok(self.system.step_one_observed(obs))
    }

    fn run_until(&mut self, limit: Tick) {
        self.system.run_until(limit);
    }

    fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    fn set_fault_policy(&mut self, policy: mimop_core::board::FaultPolicy) -> Result<(), String> {
        self.system.set_fault_policy(policy);
        Ok(())
    }

    fn fault_policy(&self) -> Option<mimop_core::board::FaultPolicy> {
        Some(self.system.fault_policy())
    }

    fn set_mmio_policy(&mut self, policy: mimop_core::board::MmioPolicy) -> Result<(), String> {
        self.system.set_mmio_policy(policy);
        Ok(())
    }

    fn mmio_policy(&self) -> Option<mimop_core::board::MmioPolicy> {
        Some(self.system.mmio_policy())
    }

    fn lenient_mmio_warning_count(&self) -> usize {
        self.system.lenient_mmio_warning_count()
    }

    fn lenient_mmio_warnings_from(&self, start: usize) -> Vec<String> {
        self.system.lenient_mmio_warnings_from(start)
    }

    fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.system.lenient_mmio_warnings()
    }

    fn lockup_report(&self) -> Option<mimop_core::board::LockupReport> {
        self.system.lockup_report()
    }

    fn current_tick(&self) -> Tick {
        self.system.current_tick()
    }

    fn sys_clk_hz(&self) -> u64 {
        150_000_000
    }

    fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    fn board_name(&self) -> &'static str {
        // Must match the selector string in WebSystem::create.
        "xiao-rp2350"
    }

    fn rtt_capability(&mut self) -> Option<mimop_core::rtt_poller::RttCapability<'_>> {
        // Same wiring as the Pico 2: window and accessor are advertised
        // together so neither half can go missing on its own.
        Some(mimop_core::rtt_poller::RttCapability {
            scan_range: mimop_core::rtt_poller::RttScanRange::rp2350(),
            memory: &mut self.system,
        })
    }
}

impl mimop_core::board_io::BoardInput for XiaoRp2350System {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        match index {
            0 => self.system.periph.uart0.inject_rx(byte),
            1 => self.system.periph.uart1.inject_rx(byte),
            _ => {}
        }
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        self.system.push_uart_rx_paced(index, byte)
    }
    fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop_core::fault::UartLineError,
    ) -> mimop_core::board::UartRxAccept {
        self.system.push_uart_rx_paced_error(index, byte, error)
    }

    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        self.system.set_uart_rx_baud_override(index, baud);
    }

    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_bus_component(
        &mut self,
        spec: &mimop_core::bus_component::BusComponentSpec,
    ) -> Result<usize, mimop_core::board_io::InputError> {
        self.system
            .periph
            .attach_bus_component(spec)
            .map_err(mimop_core::board_io::InputError::InvalidArgument)
    }

    fn i2c_transfer(
        &mut self,
        x: mimop_core::board_io::I2cTransfer,
    ) -> Result<(), mimop_core::board_io::InputError> {
        let hz = mimop_core::board::BoardSystem::sys_clk_hz(self) as u32;
        self.system
            .periph
            .i2c_bus
            .input(self.system.current_tick.0, hz, x)
    }
    fn take_i2c_result(&mut self) -> Option<mimop_core::board_io::I2cResult> {
        self.system.periph.i2c_bus.result()
    }

    fn usb(&mut self) -> Option<&mut dyn mimop_core::usb::UsbHost> {
        Some(&mut self.system)
    }
    fn fault_capabilities(&self) -> mimop_core::fault::FaultCapabilities {
        use mimop_core::fault::UartLineError::{Break, Framing, Parity};
        mimop_core::fault::FaultCapabilities {
            registers: self.system.fault_register_capabilities(),
            flash: vec![mimop_core::fault::MemRegion {
                name: "FLASH".into(),
                base: 0x1000_0000,
                len: self.system.bus.xip().size() as u64,
            }],
            sram: vec![mimop_core::fault::MemRegion {
                name: "SRAM".into(),
                base: Rp2350System::SRAM_FAULT_BASE,
                len: Rp2350System::SRAM_FAULT_LEN,
            }],
            uart_rx_errors: vec![
                (0, vec![Framing, Parity, Break]),
                (1, vec![Framing, Parity, Break]),
            ],
            watchdog_reset: true,
            dma_channels: 16,
        }
    }
    fn inject_fault(
        &mut self,
        fault: &mimop_core::fault::Fault,
    ) -> Result<(), mimop_core::board_io::InputError> {
        match fault {
            mimop_core::fault::Fault::RegXor { core, reg, xor } => {
                self.system.inject_reg_xor(*core, reg, *xor)
            }
            mimop_core::fault::Fault::FlashXor { addr, xor } => {
                self.system.inject_flash_xor(*addr, *xor)
            }
            mimop_core::fault::Fault::SramXor { addr, xor } => {
                self.system.inject_sram_xor(*addr, *xor)
            }
            mimop_core::fault::Fault::WatchdogReset => {
                self.system.inject_watchdog_reset();
                Ok(())
            }
            mimop_core::fault::Fault::DmaBusError { channel, kind } => {
                self.system.dma.inject_bus_error(*channel, *kind)
            }
            _ => Err(mimop_core::board_io::InputError::Unsupported(
                fault.kind_name().into(),
            )),
        }
    }

    fn input_capabilities(&self) -> mimop_core::board_io::InputCapabilities {
        mimop_core::board_io::InputCapabilities {
            gpio_drive_mask: HOST_DRIVE_MASK,
            buttons: Vec::new(),
            adc_channels: 0b111,
            paced_uart_ports: 0b11,
            ethernet: false,
            usb: true,
            reset: false,
        }
    }
    fn drive_gpio(
        &mut self,
        pin: u8,
        level: Option<bool>,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if pin >= 64 || HOST_DRIVE_MASK & (1u64 << pin) == 0 {
            return Err(mimop_core::board_io::InputError::InvalidArgument(format!(
                "GPIO {pin}"
            )));
        }
        let bit = 1u64 << pin;
        match level {
            Some(high) => {
                self.host_drive.drive |= bit;
                if high {
                    self.host_drive.level |= bit;
                } else {
                    self.host_drive.level &= !bit;
                }
            }
            None => {
                self.host_drive.drive &= !bit;
                self.host_drive.level &= !bit;
            }
        }
        self.system
            .set_gpio_drive(self.host_drive.drive, self.host_drive.level);
        Ok(())
    }
    fn set_adc_voltage(
        &mut self,
        channel: u8,
        volts: f64,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if channel >= 3 || !volts.is_finite() || volts < 0.0 || volts > u32::MAX as f64 / 1000.0 {
            return Err(mimop_core::board_io::InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        let mv = (volts * 1000.0 + 0.5) as u32;
        self.system.periph.set_adc_channel_mv(channel as usize, mv);
        self.host_adc[channel as usize] = Some(mv);
        Ok(())
    }
}

impl mimop_core::board_io::BoardSignals for XiaoRp2350System {
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.periph.uart0.drain_tx(),
            1 => self.system.periph.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }
    fn led_states(&self) -> LedStates {
        // Only the yellow user LED on GP25 (active-low) is directly observable.
        // The onboard WS2812 is a serial pixel on GP22, not three on/off
        // channels; it is exposed via `neopixel_power_on` / `neopixel_data_high`.
        LedStates::Single {
            on: self.led_user_on(),
        }
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        // Route through the SoC's resolved lo/hi GPIO banks — same wiring as
        // Pico 2 (both wrap `Rp2350System`). Hi bank bit `i` is placed at u64
        // bit `32 + i` so consumers can slice `output & (1 << gpio)` uniformly.
        let lo_out = u64::from(self.system.resolved_gpio.out());
        let lo_oe = u64::from(self.system.resolved_gpio.oe());
        let hi_out = u64::from(self.system.resolved_gpio_hi.out() & 0xFFFF) << 32;
        let hi_oe = u64::from(self.system.resolved_gpio_hi.oe() & 0xFFFF) << 32;
        GpioSnapshot::<u64> {
            output: lo_out | hi_out,
            output_enable: lo_oe | hi_oe,
            pin_count: 48,
        }
    }
    fn framebuffer(&self) -> Option<mimop_core::board_io::Framebuffer<'_>> {
        self.system.periph.spi_bus.framebuffer()
    }
    fn bus_components(&self) -> Vec<mimop_core::bus_component::BusComponentInfo> {
        self.system
            .periph
            .i2c_bus
            .component_info(&self.system.periph.spi_bus)
    }

    fn gpio_pad_levels(&self) -> Option<u64> {
        let lo = &self.system.resolved_gpio;
        let hi = &self.system.resolved_gpio_hi;
        Some(
            u64::from((lo.out() & lo.oe()) | (lo.input() & !lo.oe()))
                | (u64::from(((hi.out() & hi.oe()) | (hi.input() & !hi.oe())) & 0xffff) << 32),
        )
    }
    fn external_gpio_drive(&self) -> mimop_core::board_io::GpioDrive {
        self.host_drive
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        self.host_adc.get(channel as usize).copied().flatten()
    }
    fn uart_tx_line_config(&self, port: u8) -> Option<mimop_core::board_io::UartLineConfig> {
        match port {
            0 => self.system.periph.uart0.tx_line_config(),
            1 => self.system.periph.uart1.tx_line_config(),
            _ => None,
        }
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<mimop_core::board_io::UartLineConfig> {
        match port {
            0 => self.system.periph.uart0.rx_line_config(),
            1 => self.system.periph.uart1.rx_line_config(),
            _ => None,
        }
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        if let Some(pin) = mimop_core::board_io::default_pin_by_name(name) {
            return (pin < 30).then_some(pin);
        }
        let n = name.trim().to_ascii_lowercase();
        let index = n
            .strip_prefix('d')
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|i| *i < 11)
            .or_else(|| {
                n.strip_prefix('a')
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|i| *i < 4)
            })?;
        match XiaoRp2350Meta::PIN_MAP[index].function {
            PinFunction::Gpio(pin) | PinFunction::GpioAdc(pin, _) => Some(pin),
            _ => None,
        }
    }
}

impl mimop_core::rtt_poller::RttMemory for XiaoRp2350System {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::read_memory(self.soc(), addr, buf)
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::write_memory(self.soc_mut(), addr, data)
    }
}
impl mimop_core::semihosting::SemihostTarget for XiaoRp2350System {
    fn semihost_pending(&self) -> Option<mimop_core::debug::CoreId> {
        mimop_core::semihosting::SemihostTarget::semihost_pending(self.soc())
    }
    fn semihost_args(&self, core: mimop_core::debug::CoreId) -> (u32, u32) {
        mimop_core::semihosting::SemihostTarget::semihost_args(self.soc(), core)
    }
    fn semihost_complete(&mut self, core: mimop_core::debug::CoreId, r0: u32) {
        mimop_core::semihosting::SemihostTarget::semihost_complete(self.soc_mut(), core, r0);
    }
}

#[cfg(test)]
include!("lib_tests.rs");
