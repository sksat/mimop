//! Raspberry Pi Pico board profile for the mimop RP2040 emulator.
//!
//! This crate provides `PicoSystem`, a board-level wrapper around `Rp2040System`
//! with Pico-specific fixed wiring: LED on GPIO25, VBUS sense on GPIO24,
//! 40-pin header mapping, and BOOTSEL state.
//!
//! Runtime behavior (LED observation, USB attach) is owned by `PicoSystem`,
//! NOT by the shared `BoardMeta` trait — different boards implement these
//! differently (e.g., Pico W uses CYW43 for LED and VBUS sense).

pub use mimop_core::time::Tick;
pub use mimop_rp2040 as rp2040;

mod state;

use mimop_components::gpio::compile::CompileError;
use mimop_components::gpio::graph::GpioWiring;
use mimop_components::gpio::runtime::{GpioComponents, RuntimeError};
use mimop_core::usb::UsbHost;
use mimop_rp2040::board::{BoardMeta, PinFunction, PinMapping};
use mimop_rp2040::system::Rp2040System;

const LED_GPIO: u8 = 25;
const VBUS_SENSE_GPIO: u8 = 24;

/// Board identity, flash size, and 40-pin header map for the Raspberry Pi Pico.
pub struct PicoMeta;

impl BoardMeta for PicoMeta {
    const NAME: &'static str = "Raspberry Pi Pico";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    // Pico 40-pin header mapping (from official Pico datasheet).
    // With USB at the top, pins 1-20 run down the left side and 21-40 up the right.
    const PIN_MAP: &'static [PinMapping] = &[
        PinMapping {
            physical_pin: 1,
            function: PinFunction::Gpio(0),
        },
        PinMapping {
            physical_pin: 2,
            function: PinFunction::Gpio(1),
        },
        PinMapping {
            physical_pin: 3,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 4,
            function: PinFunction::Gpio(2),
        },
        PinMapping {
            physical_pin: 5,
            function: PinFunction::Gpio(3),
        },
        PinMapping {
            physical_pin: 6,
            function: PinFunction::Gpio(4),
        },
        PinMapping {
            physical_pin: 7,
            function: PinFunction::Gpio(5),
        },
        PinMapping {
            physical_pin: 8,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 9,
            function: PinFunction::Gpio(6),
        },
        PinMapping {
            physical_pin: 10,
            function: PinFunction::Gpio(7),
        },
        PinMapping {
            physical_pin: 11,
            function: PinFunction::Gpio(8),
        },
        PinMapping {
            physical_pin: 12,
            function: PinFunction::Gpio(9),
        },
        PinMapping {
            physical_pin: 13,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 14,
            function: PinFunction::Gpio(10),
        },
        PinMapping {
            physical_pin: 15,
            function: PinFunction::Gpio(11),
        },
        PinMapping {
            physical_pin: 16,
            function: PinFunction::Gpio(12),
        },
        PinMapping {
            physical_pin: 17,
            function: PinFunction::Gpio(13),
        },
        PinMapping {
            physical_pin: 18,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 19,
            function: PinFunction::Gpio(14),
        },
        PinMapping {
            physical_pin: 20,
            function: PinFunction::Gpio(15),
        },
        PinMapping {
            physical_pin: 21,
            function: PinFunction::Gpio(16),
        },
        PinMapping {
            physical_pin: 22,
            function: PinFunction::Gpio(17),
        },
        PinMapping {
            physical_pin: 23,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 24,
            function: PinFunction::Gpio(18),
        },
        PinMapping {
            physical_pin: 25,
            function: PinFunction::Gpio(19),
        },
        PinMapping {
            physical_pin: 26,
            function: PinFunction::Gpio(20),
        },
        PinMapping {
            physical_pin: 27,
            function: PinFunction::Gpio(21),
        },
        PinMapping {
            physical_pin: 28,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 29,
            function: PinFunction::Gpio(22),
        },
        PinMapping {
            physical_pin: 30,
            function: PinFunction::Run,
        },
        PinMapping {
            physical_pin: 31,
            function: PinFunction::GpioAdc(26, 0),
        },
        PinMapping {
            physical_pin: 32,
            function: PinFunction::GpioAdc(27, 1),
        },
        PinMapping {
            physical_pin: 33,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 34,
            function: PinFunction::GpioAdc(28, 2),
        },
        PinMapping {
            physical_pin: 35,
            function: PinFunction::AdcVref,
        },
        PinMapping {
            physical_pin: 36,
            function: PinFunction::Power3v3,
        },
        PinMapping {
            physical_pin: 37,
            function: PinFunction::Power3v3En,
        },
        PinMapping {
            physical_pin: 38,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 39,
            function: PinFunction::PowerVsys,
        },
        PinMapping {
            physical_pin: 40,
            function: PinFunction::Vbus,
        },
    ];
}

/// Error from circuit-related operations on PicoSystem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PicoComponentError {
    /// No circuit is currently loaded.
    NoComponents,
    /// Circuit compilation failed.
    Compile(CompileError),
    /// Runtime operation failed on the loaded circuit.
    Runtime(RuntimeError),
}

impl From<CompileError> for PicoComponentError {
    fn from(e: CompileError) -> Self {
        PicoComponentError::Compile(e)
    }
}

impl From<RuntimeError> for PicoComponentError {
    fn from(e: RuntimeError) -> Self {
        PicoComponentError::Runtime(e)
    }
}

/// Raspberry Pi Pico board system.
///
/// Wraps `Rp2040System` with Pico-specific runtime state and behavior:
/// - LED observation via resolved GPIO25
/// - USB VBUS sense via GPIO24 board input injection
/// - BOOTSEL button state (stored, no SoC effect yet)
///
/// Uses explicit delegation (not `Deref`) to maintain board-level boundary.
/// `soc()` / `soc_mut()` provide escape hatches for direct SoC access.
pub struct PicoSystem {
    system: Rp2040System,
    bootsel_pressed: bool,
    circuit: Option<GpioComponents>,
    host_drive: mimop_core::board_io::GpioDrive,
    host_adc: [Option<u32>; 4],
    button_labels: Vec<(String, usize)>,
    firmware_fingerprint: Option<[u8; 32]>,
}

/// Default Pico silicon: RP2040 B2 in its sole QFN56 package.
/// B2 has been the production stepping since 2021; early Pico units shipped
/// B0/B1, selectable with `--revision`. Vendors do not publish per-unit stepping.
pub const DEFAULT_VARIANT: mimop_rp_common::errata::ChipVariant =
    mimop_rp_common::errata::ChipVariant::rp2040_default();

impl PicoSystem {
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

    /// Wrap an already-initialized `Rp2040System` in a Pico board profile.
    /// Used by CLI modes (BMP remote) that take ownership of the SoC
    /// temporarily and need to return it to a board wrapper afterwards.
    pub fn from_soc(system: Rp2040System) -> Self {
        Self {
            firmware_fingerprint: None,
            system,
            bootsel_pressed: false,
            circuit: None,
            host_drive: mimop_core::board_io::GpioDrive::default(),
            host_adc: [None; 4],
            button_labels: Vec::new(),
        }
    }

    /// Query LED state. On Pico, the LED is directly connected to GPIO25.
    /// Returns post-step observation (may be stale between steps).
    pub fn led_on(&self) -> bool {
        self.system.resolved_gpio.is_output_high(LED_GPIO)
    }

    /// Query BOOTSEL button state.
    /// The state is propagated to the SoC's QSPI SS input.
    pub fn bootsel_pressed(&self) -> bool {
        self.bootsel_pressed
    }

    /// Whether VBUS sense (GPIO24) is currently asserted.
    pub fn usb_attached(&self) -> bool {
        self.system.cable_plugged()
    }

    /// Set the BOOTSEL button state on the SoC's QSPI SS input.
    pub fn set_bootsel(&mut self, pressed: bool) {
        self.bootsel_pressed = pressed;
        self.system.set_bootsel(pressed);
    }

    /// Set USB attach state. On Pico, VBUS sense is on GPIO24.
    /// Eagerly propagates to SoC via board GPIO input injection.
    pub fn set_usb_attached(&mut self, attached: bool) {
        self.system.set_cable(attached);
        let mask = 1u32 << VBUS_SENSE_GPIO;
        let value = if attached { mask } else { 0 };
        self.system.update_board_gpio_input(mask, value);
    }

    /// Load an external circuit from a graph definition.
    ///
    /// Compiles the graph, sets circuit GPIO input from button states,
    /// and synchronizes LED states from current SoC pin levels.
    ///
    /// On success, replaces any previously loaded circuit.
    /// On failure, the previous circuit (if any) is preserved.
    pub fn load_components(&mut self, graph: &GpioWiring) -> Result<(), PicoComponentError> {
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
    ///
    /// Updates the button state and immediately propagates to SoC GPIO input.
    /// LED observer states are updated on the next `step_one()` call.
    pub fn press_button(&mut self, component_index: usize) -> Result<(), PicoComponentError> {
        let circuit = self
            .circuit
            .as_mut()
            .ok_or(PicoComponentError::NoComponents)?;
        circuit.set_button(component_index, true)?;
        self.system
            .set_circuit_gpio_input(circuit.compute_gpio_input());
        Ok(())
    }

    /// Release a button in the external circuit.
    ///
    /// Updates the button state and immediately propagates to SoC GPIO input.
    /// LED observer states are updated on the next `step_one()` call.
    pub fn release_button(&mut self, component_index: usize) -> Result<(), PicoComponentError> {
        let circuit = self
            .circuit
            .as_mut()
            .ok_or(PicoComponentError::NoComponents)?;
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
        F: FnMut(&PicoSystem),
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

    /// Replaces the whole host drive word; board and circuit inputs remain
    /// separate OR-merged layers.
    pub fn set_gpio_input(&mut self, value: u32) {
        self.host_drive = mimop_core::board_io::GpioDrive {
            drive: (1u64 << 30) - 1,
            level: u64::from(value) & ((1u64 << 30) - 1),
        };
        self.system.set_gpio_input(value);
    }
}

impl Default for PicoSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl mimop_core::board::BoardDebug for PicoSystem {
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
impl mimop_core::board::BoardSystem for PicoSystem {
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
        PicoSystem::step_one(self).is_some()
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
        PicoSystem::run_until(self, limit);
    }

    fn is_halted(&self) -> bool {
        PicoSystem::is_halted(self)
    }

    fn halt_reason(&self) -> Option<&str> {
        PicoSystem::halt_reason(self)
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
        "pico"
    }

    fn rtt_capability(&mut self) -> Option<mimop_core::rtt_poller::RttCapability<'_>> {
        // Scan window + accessor advertised together.
        // RP2040 SRAM: 264 KB at 0x2000_0000 (datasheet §2.1);
        // `Rp2040System` implements RttMemory via the DebugTarget blanket impl.
        Some(mimop_core::rtt_poller::RttCapability {
            scan_range: mimop_core::rtt_poller::RttScanRange::rp2040(),
            memory: &mut self.system,
        })
    }
}

impl UsbHost for PicoSystem {
    fn cable_plugged(&self) -> bool {
        self.usb_attached()
    }
    fn set_cable(&mut self, plugged: bool) {
        self.set_usb_attached(plugged);
    }
    fn send_capacity(&self) -> usize {
        self.system.send_capacity()
    }
    fn send(&mut self, bytes: &[u8]) -> usize {
        self.system.send(bytes)
    }
    fn receive(&mut self) -> Vec<u8> {
        self.system.receive()
    }
    fn set_dtr(&mut self, high: bool) {
        self.system.set_dtr(high);
    }
    fn status(&self) -> mimop_core::usb::Status {
        self.system.status()
    }
    fn extra_functions(&self) -> u8 {
        self.system.extra_functions()
    }
}

/// RP2040 inputs are OR-merged with board and circuit layers: low cannot
/// override another high layer, and release samples low without a pull model.
/// Duplicate circuit button labels resolve to the first component in graph order.
impl mimop_core::board_io::BoardInput for PicoSystem {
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
        Some(self)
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

impl mimop_core::board_io::BoardSignals for PicoSystem {
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.periph.uart0.drain_tx(),
            1 => self.system.periph.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }
    fn led_states(&self) -> mimop_core::board::LedStates {
        mimop_core::board::LedStates::Single { on: self.led_on() }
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
        mimop_core::board_io::default_pin_by_name(name).filter(|pin| *pin < 30)
    }
}

impl mimop_core::rtt_poller::RttMemory for PicoSystem {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::read_memory(self.soc(), addr, buf)
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::write_memory(self.soc_mut(), addr, data)
    }
}
impl mimop_core::semihosting::SemihostTarget for PicoSystem {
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
