//! Seeeduino XIAO RP2040 board profile for the mimop RP2040 emulator.
//!
//! This crate provides `XiaoRp2040System`, a board-level wrapper around `Rp2040System`
//! with XIAO-specific fixed wiring: 3-color LED (active-low) on GPIO17/16/25,
//! NeoPixel on GPIO11(power)/GPIO12(data), 14-pin header mapping, and BOOTSEL state.
//!
//! Runtime behavior (LED observation, NeoPixel state) is owned by `XiaoRp2040System`,
//! NOT by the shared `BoardMeta` trait — different boards implement these
//! differently (e.g., Pico has single LED on GPIO25, XIAO has 3 + NeoPixel).

pub use mimop_core::time::Tick;
pub use mimop_rp2040 as rp2040;

mod state;

use mimop_components::gpio::compile::CompileError;
use mimop_components::gpio::graph::GpioWiring;
use mimop_components::gpio::runtime::{GpioComponents, RuntimeError};
use mimop_rp2040::board::{BoardMeta, PinFunction, PinMapping};
use mimop_rp2040::system::Rp2040System;

/// Red LED GPIO (active-low).
const LED_RED_GPIO: u8 = 17;
/// Green LED GPIO (active-low).
const LED_GREEN_GPIO: u8 = 16;
/// Blue LED GPIO (active-low).
const LED_BLUE_GPIO: u8 = 25;
/// NeoPixel power control GPIO (active-high).
const NEOPIXEL_POWER_GPIO: u8 = 11;
/// NeoPixel data GPIO.
const NEOPIXEL_DATA_GPIO: u8 = 12;

/// Board identity, flash size, and 14-pin header map for the Seeeduino XIAO RP2040.
pub struct XiaoRp2040Meta;

impl BoardMeta for XiaoRp2040Meta {
    const NAME: &'static str = "Seeeduino XIAO RP2040";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    // XIAO RP2040 14-pin header mapping (from Seeed Studio wiki/schematic).
    // Physical pins 1-14: D0-D10 (GPIO), then 3V3, GND, 5V.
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
            function: PinFunction::GpioAdc(29, 3),
        }, // D3/A3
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

/// Error from circuit-related operations on XiaoRp2040System.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XiaoRp2040ComponentError {
    /// No circuit is currently loaded.
    NoComponents,
    /// Circuit compilation failed.
    Compile(CompileError),
    /// Runtime operation failed on the loaded circuit.
    Runtime(RuntimeError),
}

impl From<CompileError> for XiaoRp2040ComponentError {
    fn from(e: CompileError) -> Self {
        XiaoRp2040ComponentError::Compile(e)
    }
}

impl From<RuntimeError> for XiaoRp2040ComponentError {
    fn from(e: RuntimeError) -> Self {
        XiaoRp2040ComponentError::Runtime(e)
    }
}

/// Seeeduino XIAO RP2040 board system.
///
/// Wraps `Rp2040System` with XIAO-specific runtime state and behavior:
/// - 3-color LED observation via resolved GPIO17/16/25 (active-low)
/// - NeoPixel power/data observation via GPIO11/12
/// - BOOTSEL button state (stored, no SoC effect yet)
///
/// Uses explicit delegation (not `Deref`) to maintain board-level boundary.
/// `soc()` / `soc_mut()` provide escape hatches for direct SoC access.
pub struct XiaoRp2040System {
    system: Rp2040System,
    bootsel_pressed: bool,
    circuit: Option<GpioComponents>,
    host_drive: mimop_core::board_io::GpioDrive,
    host_adc: [Option<u32>; 4],
    button_labels: Vec<(String, usize)>,
    firmware_fingerprint: Option<[u8; 32]>,
}

/// Default XIAO RP2040 silicon: RP2040 B2 in its sole QFN56 package.
/// B2 has been the production stepping since 2021; early RP2040 boards shipped
/// B0/B1, selectable with `--revision`. Vendors do not publish per-unit stepping.
pub const DEFAULT_VARIANT: mimop_rp_common::errata::ChipVariant =
    mimop_rp_common::errata::ChipVariant::rp2040_default();

impl XiaoRp2040System {
    /// SHA-256 of the exact firmware image bytes passed to the loader.
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }

    /// Record the firmware image provenance used in a saved-state header.
    pub fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.firmware_fingerprint = fingerprint;
    }

    /// Construct this board with a selected RP2040 boot path.
    pub fn with_boot_mode(mode: mimop_rp2040::bootrom::BootMode) -> Result<Self, String> {
        let mut board = Self::new();
        board.system.set_boot_mode(mode)?;
        Ok(board)
    }

    pub fn with_errata(
        config: mimop_rp_common::errata::ErrataConfig,
    ) -> Result<Self, mimop_rp_common::errata::ErrataError> {
        let system = Rp2040System::with_errata(config)?;
        let mut board = Self::new();
        board.system = system;
        Ok(board)
    }
    pub fn new() -> Self {
        Self {
            system: Rp2040System::with_errata(mimop_rp_common::errata::ErrataConfig::new(
                DEFAULT_VARIANT,
            ))
            .expect("board default variant"),
            bootsel_pressed: false,
            circuit: None,
            host_drive: mimop_core::board_io::GpioDrive::default(),
            host_adc: [None; 4],
            firmware_fingerprint: None,
            button_labels: Vec::new(),
        }
    }

    /// Query red LED state. Active-low: LED is on when GPIO17 is output-enabled and driven LOW.
    pub fn led_red_on(&self) -> bool {
        let gpio = &self.system.resolved_gpio;
        gpio.pin_oe(LED_RED_GPIO) && !gpio.pin_out(LED_RED_GPIO)
    }

    /// Query green LED state. Active-low: LED is on when GPIO16 is output-enabled and driven LOW.
    pub fn led_green_on(&self) -> bool {
        let gpio = &self.system.resolved_gpio;
        gpio.pin_oe(LED_GREEN_GPIO) && !gpio.pin_out(LED_GREEN_GPIO)
    }

    /// Query blue LED state. Active-low: LED is on when GPIO25 is output-enabled and driven LOW.
    pub fn led_blue_on(&self) -> bool {
        let gpio = &self.system.resolved_gpio;
        gpio.pin_oe(LED_BLUE_GPIO) && !gpio.pin_out(LED_BLUE_GPIO)
    }

    /// Query NeoPixel power state. Active-high: power is on when GPIO11 is output-enabled and HIGH.
    pub fn neopixel_power_on(&self) -> bool {
        self.system
            .resolved_gpio
            .is_output_high(NEOPIXEL_POWER_GPIO)
    }

    /// Query NeoPixel data line state. HIGH when GPIO12 is output-enabled and driven HIGH.
    pub fn neopixel_data_high(&self) -> bool {
        self.system.resolved_gpio.is_output_high(NEOPIXEL_DATA_GPIO)
    }

    /// Query BOOTSEL button state.
    /// The state is propagated to the SoC's QSPI SS input.
    pub fn bootsel_pressed(&self) -> bool {
        self.bootsel_pressed
    }

    /// Set the BOOTSEL button state on the SoC's QSPI SS input.
    pub fn set_bootsel(&mut self, pressed: bool) {
        self.bootsel_pressed = pressed;
        self.system.set_bootsel(pressed);
    }

    /// Load an external circuit from a graph definition.
    ///
    /// Compiles the graph, sets circuit GPIO input from button states,
    /// and synchronizes LED states from current SoC pin levels.
    ///
    /// On success, replaces any previously loaded circuit.
    /// On failure, the previous circuit (if any) is preserved.
    pub fn load_components(&mut self, graph: &GpioWiring) -> Result<(), XiaoRp2040ComponentError> {
        let mut circuit = GpioComponents::new(graph)?;
        let input = circuit.compute_gpio_input();
        self.system.set_circuit_gpio_input(input);
        circuit.propagate_output(u64::from(self.system.pin_levels()));
        self.button_labels = graph
            .components
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                d.component_type == mimop_components::gpio::component::ComponentType::PushButton
            })
            .map(|(i, d)| (d.label.clone(), i))
            .collect();
        self.circuit = Some(circuit);
        Ok(())
    }

    /// Unload the current external circuit, resetting circuit GPIO input to 0.
    pub fn unload_components(&mut self) {
        self.circuit = None;
        self.button_labels.clear();
        self.system.set_circuit_gpio_input(0);
    }

    /// Press a button in the external circuit.
    pub fn press_button(&mut self, component_index: usize) -> Result<(), XiaoRp2040ComponentError> {
        let circuit = self
            .circuit
            .as_mut()
            .ok_or(XiaoRp2040ComponentError::NoComponents)?;
        circuit.set_button(component_index, true)?;
        self.system
            .set_circuit_gpio_input(circuit.compute_gpio_input());
        Ok(())
    }

    /// Release a button in the external circuit.
    pub fn release_button(
        &mut self,
        component_index: usize,
    ) -> Result<(), XiaoRp2040ComponentError> {
        let circuit = self
            .circuit
            .as_mut()
            .ok_or(XiaoRp2040ComponentError::NoComponents)?;
        circuit.set_button(component_index, false)?;
        self.system
            .set_circuit_gpio_input(circuit.compute_gpio_input());
        Ok(())
    }

    /// Read-only access to the external circuit, if loaded.
    pub fn components(&self) -> Option<&GpioComponents> {
        self.circuit.as_ref()
    }

    /// Read-only access to the underlying SoC system.
    pub fn soc(&self) -> &Rp2040System {
        &self.system
    }

    /// Mutable access to the underlying SoC system.
    /// Escape hatch: board state consistency is the caller's responsibility.
    pub fn soc_mut(&mut self) -> &mut Rp2040System {
        &mut self.system
    }

    pub fn load_elf(
        &mut self,
        elf_data: &[u8],
    ) -> Result<mimop_rp2040::elf::ElfLoadResult, mimop_rp2040::elf::ElfError> {
        self.system.load_elf(elf_data).inspect(|_| {
            self.firmware_fingerprint = Some(mimop_core::state::firmware_fingerprint(elf_data))
        })
    }

    pub fn step_one(&mut self) -> Option<Tick> {
        let tick = self.system.step_one();
        if let Some(circuit) = &mut self.circuit {
            circuit.propagate_output(u64::from(self.system.pin_levels()));
        }
        tick
    }

    pub fn run_until(&mut self, limit: Tick) {
        // Fast path: no circuit to propagate — run the tight SoC loop
        // without per-step circuit checks and Option construction.
        if self.circuit.is_none() {
            self.system.run_until(limit);
            return;
        }
        while self.system.current_tick < limit && !self.system.is_halted() {
            if self.step_one().is_none() {
                break;
            }
        }
    }

    pub fn run_until_with<F>(&mut self, limit: Tick, mut observer: F)
    where
        F: FnMut(&XiaoRp2040System),
    {
        while self.system.current_tick < limit && !self.system.is_halted() {
            if self.step_one().is_none() {
                break;
            }
            observer(self);
        }
    }

    pub fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    pub fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    /// Replaces the whole host drive word; circuit inputs remain a separate
    /// OR-merged layer.
    pub fn set_gpio_input(&mut self, value: u32) {
        self.host_drive = mimop_core::board_io::GpioDrive {
            drive: (1u64 << 30) - 1,
            level: u64::from(value) & ((1u64 << 30) - 1),
        };
        self.system.set_gpio_input(value);
    }
}

impl Default for XiaoRp2040System {
    fn default() -> Self {
        Self::new()
    }
}

impl mimop_core::board::BoardDebug for XiaoRp2040System {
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
impl mimop_core::board::BoardSystem for XiaoRp2040System {
    fn load_elf(&mut self, data: &[u8]) -> Result<mimop_core::board::LoadResult, String> {
        let result = self.system.load_elf(data).map_err(|e| format!("{e:?}"))?;
        self.firmware_fingerprint = Some(mimop_core::state::firmware_fingerprint(data));
        Ok(mimop_core::board::LoadResult {
            segments_loaded: result.segments_loaded,
            bytes_loaded: result.bytes_loaded,
            entry_point: result.entry_point,
        })
    }

    fn step_one(&mut self) -> bool {
        XiaoRp2040System::step_one(self).is_some()
    }

    fn step_one_observed(
        &mut self,
        obs: &mut dyn mimop_core::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        let tick = self.system.step_one_observed(obs);
        if let Some(circuit) = &mut self.circuit {
            circuit.propagate_output(u64::from(self.system.pin_levels()));
        }
        Ok(tick.is_some())
    }

    fn run_until(&mut self, limit: Tick) {
        XiaoRp2040System::run_until(self, limit);
    }

    fn is_halted(&self) -> bool {
        XiaoRp2040System::is_halted(self)
    }

    fn halt_reason(&self) -> Option<&str> {
        XiaoRp2040System::halt_reason(self)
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
        self.system.current_tick
    }

    fn sys_clk_hz(&self) -> u64 {
        125_000_000
    }

    fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    fn board_name(&self) -> &'static str {
        // Must match the selector string in WebSystem::create.
        "xiao-rp2040"
    }

    fn rtt_capability(&mut self) -> Option<mimop_core::rtt_poller::RttCapability<'_>> {
        // Scan window and accessor are advertised together. `Rp2040System`
        // implements RttMemory via the DebugTarget blanket impl.
        Some(mimop_core::rtt_poller::RttCapability {
            scan_range: mimop_core::rtt_poller::RttScanRange::rp2040(),
            memory: &mut self.system,
        })
    }
}

#[cfg(test)]
mod board_io_contract_tests {
    use super::*;
    use mimop_core::board_io::{BoardInput, BoardSignals, GpioDrive, InputError};

    #[test]
    fn host_drive_and_release_are_sampled_and_reported() {
        let mut board = XiaoRp2040System::new();
        assert_eq!(board.input_capabilities().gpio_drive_mask, (1u64 << 30) - 1);
        board.drive_gpio(2, Some(true)).unwrap();
        assert_eq!(
            board.external_gpio_drive(),
            GpioDrive { drive: 4, level: 4 }
        );
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
        board.drive_gpio(2, Some(false)).unwrap();
        assert_eq!(board.gpio_pad_levels().unwrap() & 4, 0);
        board.drive_gpio(2, None).unwrap();
        assert_eq!(board.external_gpio_drive(), GpioDrive::default());
        assert!(matches!(
            board.drive_gpio(30, Some(true)),
            Err(InputError::InvalidArgument(_))
        ));
        assert!(board.input_capabilities().reset);
        board.reset().unwrap();
    }

    #[test]
    fn aliases_and_uart_capabilities_match_board() {
        let board = XiaoRp2040System::new();
        assert_eq!(board.pin_by_name("GP2"), Some(2));
        assert_eq!(board.pin_label(2), "gpio2");
        assert_eq!(board.input_capabilities().paced_uart_ports, 3);
        assert_eq!(board.uart_tx_line_config(7), None);
    }
}

/// RP2040 inputs are OR-merged with board and circuit layers: low cannot
/// override another high layer, and release samples low without a pull model.
/// Duplicate circuit button labels resolve to the first component in graph order.
impl mimop_core::board_io::BoardInput for XiaoRp2040System {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        match index {
            0 => self.system.periph.uart0.inject_rx(byte),
            1 => self.system.periph.uart1.inject_rx(byte),
            _ => {}
        }
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> mimop_core::board::UartRxAccept {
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
            registers: vec![
                (0, mimop_core::fault::arm_register_names()),
                (1, mimop_core::fault::arm_register_names()),
            ],
            flash: vec![mimop_core::fault::MemRegion {
                name: "FLASH".into(),
                base: 0x1000_0000,
                len: self.system.bus.flash().size() as u64,
            }],
            sram: vec![mimop_core::fault::MemRegion {
                name: "SRAM".into(),
                base: Rp2040System::SRAM_FAULT_BASE,
                len: Rp2040System::SRAM_FAULT_LEN,
            }],
            uart_rx_errors: vec![
                (0, vec![Framing, Parity, Break]),
                (1, vec![Framing, Parity, Break]),
            ],
            watchdog_reset: true,
            dma_channels: 12,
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
                if let Some(circuit) = &mut self.circuit {
                    circuit.propagate_output(u64::from(self.system.pin_levels()));
                }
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
            gpio_drive_mask: (1u64 << 30) - 1,
            buttons: std::iter::once("bootsel".to_string())
                .chain(self.button_labels.iter().map(|(label, _)| label.clone()))
                .collect(),
            adc_channels: 0b1111,
            paced_uart_ports: 0b11,
            ethernet: false,
            usb: true,
            reset: true,
        }
    }
    fn reset(&mut self) -> Result<(), mimop_core::board_io::InputError> {
        self.system.run_pin_reset();
        if let Some(circuit) = &mut self.circuit {
            circuit.propagate_output(u64::from(self.system.pin_levels()));
        }
        Ok(())
    }
    fn drive_gpio(
        &mut self,
        pin: u8,
        level: Option<bool>,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if pin >= 30 {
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
            .set_gpio_drive(self.host_drive.drive as u32, self.host_drive.level as u32);
        Ok(())
    }
    fn set_button(
        &mut self,
        name: &str,
        pressed: bool,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if name.eq_ignore_ascii_case("bootsel") {
            self.set_bootsel(pressed);
            return Ok(());
        }
        if let Some((_, index)) = self.button_labels.iter().find(|(label, _)| label == name) {
            let result = if pressed {
                self.press_button(*index)
            } else {
                self.release_button(*index)
            };
            return result
                .map_err(|e| mimop_core::board_io::InputError::InvalidArgument(format!("{e:?}")));
        }
        Err(mimop_core::board_io::InputError::InvalidArgument(format!(
            "button {name}"
        )))
    }
    fn set_adc_voltage(
        &mut self,
        channel: u8,
        volts: f64,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if channel > 3 || !volts.is_finite() || volts < 0.0 || volts > u32::MAX as f64 / 1000.0 {
            return Err(mimop_core::board_io::InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        let mv = (volts * 1000.0 + 0.5) as u32;
        self.system.periph.adc.set_channel_mv(channel as usize, mv);
        self.host_adc[channel as usize] = Some(mv);
        Ok(())
    }
}

impl mimop_core::board_io::BoardSignals for XiaoRp2040System {
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.periph.uart0.drain_tx(),
            1 => self.system.periph.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }
    fn led_states(&self) -> mimop_core::board::LedStates {
        mimop_core::board::LedStates::Rgb {
            red: self.led_red_on(),
            green: self.led_green_on(),
            blue: self.led_blue_on(),
        }
    }
    fn gpio_output_state(&self) -> mimop_core::board::GpioSnapshot {
        mimop_core::board::GpioSnapshot::<u32> {
            output: self.system.resolved_gpio.out(),
            output_enable: self.system.resolved_gpio.oe(),
            pin_count: 30,
        }
        .into()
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
        Some(u64::from(self.system.pin_levels()))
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
        match XiaoRp2040Meta::PIN_MAP[index].function {
            PinFunction::Gpio(pin) | PinFunction::GpioAdc(pin, _) => Some(pin),
            _ => None,
        }
    }
}

#[cfg(test)]
mod board_io_detail_tests {
    use super::*;
    use mimop_core::board::BoardSystem;
    use mimop_core::board_io::{BoardInput, BoardSignals, InputError, UartParity};

    #[test]
    fn drive_survives_firmware_reload() {
        let mut board = XiaoRp2040System::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = BoardSystem::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = XiaoRp2040System::new();
        assert_eq!(board.uart_tx_line_config(0), None);
        board.soc_mut().periph.uart0.write(0x024, 26);
        board.soc_mut().periph.uart0.write(0x028, 3);
        board.soc_mut().periph.uart0.write(0x02c, 3 << 5);
        let tx = board.uart_tx_line_config(0).unwrap();
        assert_eq!(
            (tx.data_bits, tx.parity, tx.stop_bits),
            (8, UartParity::None, 1)
        );
        BoardInput::set_uart_rx_baud_override(&mut board, 0, Some(9600));
        let rx = board.uart_rx_line_config(0).unwrap();
        assert_eq!(rx.bit_ticks_den, 9600);
        assert_eq!(rx.bit_ticks_num, BoardSystem::sys_clk_hz(&board));
    }
    #[test]
    fn header_aliases_follow_pin_map() {
        let board = XiaoRp2040System::new();
        assert_eq!(board.pin_by_name("D3"), Some(29));
        assert_eq!(board.pin_by_name("A0"), Some(26));
        assert_eq!(board.pin_by_name("D10"), Some(3));
        assert_eq!(board.pin_by_name("D11"), None);
    }

    #[test]
    fn bootsel_is_advertised_and_settable() {
        let mut board = XiaoRp2040System::new();
        assert_eq!(board.input_capabilities().buttons, vec!["bootsel"]);
        board.set_button("bootsel", true).unwrap();
        assert!(board.bootsel_pressed());
    }

    #[test]
    fn raw_gpio_word_replaces_host_drive() {
        let mut board = XiaoRp2040System::new();
        board.drive_gpio(2, Some(false)).unwrap();
        board.set_gpio_input(4);
        assert_eq!(board.external_gpio_drive().drive, (1u64 << 30) - 1);
        assert_eq!(board.external_gpio_drive().level, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }
    #[test]
    fn run_pin_reset_restarts_execution_and_preserves_host_drive() {
        use mimop_components::gpio::component::ComponentType;
        use mimop_components::gpio::graph::{ComponentInstance, Connection, GpioWiring};
        let mut board = XiaoRp2040System::new();
        board
            .soc_mut()
            .set_boot_params(0x2000_0000, 0x2000_4000, 0x2000_0000);
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(0x2000_0000, &0xe7feu16.to_le_bytes());
        board.soc_mut().core0.cpu.pc = 0x2000_0000;
        board.drive_gpio(2, Some(true)).unwrap();
        board.set_bootsel(true);
        board
            .load_components(&GpioWiring {
                components: vec![ComponentInstance {
                    component_type: ComponentType::PushButton,
                    label: "key".into(),
                }],
                connections: vec![Connection {
                    gpio: 10,
                    component_index: 0,
                    port: "out".into(),
                }],
            })
            .unwrap();
        board.set_button("key", true).unwrap();
        board.step_one();
        let tick = board.soc().current_tick;
        board.soc_mut().core0.cpu.pc = 0x2000_0010;
        board.reset().unwrap();
        assert_eq!(board.soc().current_tick, tick);
        assert_eq!(board.soc().core0.cpu.pc, 0x2000_0000);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
        assert_ne!(board.gpio_pad_levels().unwrap() & (1 << 10), 0);
        assert!(board.bootsel_pressed());
        assert_eq!(board.input_capabilities().buttons, vec!["bootsel", "key"]);
        board.step_one();
        assert!(board.soc().current_tick > tick);
    }
    #[test]
    fn host_adc_shadow_survives_warm_reset_and_rejects_invalid_input() {
        let mut board = XiaoRp2040System::new();
        assert_eq!(board.host_adc_millivolts(0), None);
        board.set_adc_voltage(0, 1.650).unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        assert!(board.set_adc_voltage(4, 2.0).is_err());
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        assert!(board.set_adc_voltage(0, f64::NAN).is_err());
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        board.reset().unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
    }

    #[test]
    fn adc_voltage_validation_and_half_up_conversion() {
        let mut board = super::XiaoRp2040System::new();
        board.set_adc_voltage(0, 1.2345).unwrap();
        board.soc_mut().periph.adc.write(Tick(0), 0, 1 | 4);
        board.soc_mut().periph.adc.step(Tick(250));
        assert_eq!(board.soc_mut().periph.adc.read(4), 1235 * 4095 / 3300);
        assert!(matches!(
            board.set_adc_voltage(4, 1.0),
            Err(InputError::InvalidArgument(_))
        ));
        assert!(matches!(
            board.set_adc_voltage(0, f64::NAN),
            Err(InputError::InvalidArgument(_))
        ));
    }
}

impl mimop_core::rtt_poller::RttMemory for XiaoRp2040System {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::read_memory(self.soc(), addr, buf)
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::write_memory(self.soc_mut(), addr, data)
    }
}
impl mimop_core::semihosting::SemihostTarget for XiaoRp2040System {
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
mod semihosting_tests {
    use super::*;
    use mimop_core::{
        board::BoardSystem,
        semihosting::{Semihost, SemihostStop, run_semihosting_until},
    };
    #[test]
    fn board_driver_steps_then_intercepts() {
        let mut board = XiaoRp2040System::new();
        let pc = 0x2000_0100;
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc, &[0x00, 0xbf, 0xab, 0xbe]);
        board.soc_mut().core0.cpu.pc = pc;
        board.soc_mut().core0.cpu.r[0] = 0x10;
        let mut host = Semihost::new("", 125_000_000, 0);
        assert_eq!(
            run_semihosting_until(&mut board, &mut host, Tick(5)),
            SemihostStop::Call(0)
        );
        assert_eq!(board.current_tick(), Tick(1));
    }
}
