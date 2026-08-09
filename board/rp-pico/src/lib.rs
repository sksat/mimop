//! Raspberry Pi Pico board profile for the essiun RP2040 emulator.
//!
//! This crate provides `PicoSystem`, a board-level wrapper around `Rp2040System`
//! with Pico-specific fixed wiring: LED on GPIO25, VBUS sense on GPIO24,
//! 40-pin header mapping, and BOOTSEL state.
//!
//! Runtime behavior (LED observation, USB attach) is owned by `PicoSystem`,
//! NOT by the shared `BoardMeta` trait — different boards implement these
//! differently (e.g., Pico W uses CYW43 for LED and VBUS sense).

pub use essiun_circuit as circuit;
pub use essiun_core::time::Tick;
pub use essiun_rp2040 as rp2040;

use essiun_circuit::compile::CompileError;
use essiun_circuit::graph::CircuitGraph;
use essiun_circuit::runtime::{ExternalCircuit, RuntimeError};
use essiun_rp2040::board::{BoardMeta, PinFunction, PinMapping};
use essiun_rp2040::system::Rp2040System;

// --- Pico constants ---

const LED_GPIO: u8 = 25;
const VBUS_SENSE_GPIO: u8 = 24;

// --- PicoMeta: static board metadata ---

/// Static metadata for the Raspberry Pi Pico board.
pub struct PicoMeta;

impl BoardMeta for PicoMeta {
    const NAME: &'static str = "Raspberry Pi Pico";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    // Pico 40-pin header mapping (from official Pico datasheet).
    // Physical pins 1-40, left side odd (1,3,...,39), right side even (2,4,...,40).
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

// --- PicoSystem error types ---

/// Error from circuit-related operations on PicoSystem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PicoCircuitError {
    /// No circuit is currently loaded.
    NoCircuitLoaded,
    /// Circuit compilation failed.
    Compile(CompileError),
    /// Runtime operation failed on the loaded circuit.
    Runtime(RuntimeError),
}

impl From<CompileError> for PicoCircuitError {
    fn from(e: CompileError) -> Self {
        PicoCircuitError::Compile(e)
    }
}

impl From<RuntimeError> for PicoCircuitError {
    fn from(e: RuntimeError) -> Self {
        PicoCircuitError::Runtime(e)
    }
}

// --- PicoSystem: board-level runtime wrapper ---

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
    usb_attached: bool,
    circuit: Option<ExternalCircuit>,
}

impl PicoSystem {
    pub fn new() -> Self {
        Self {
            system: Rp2040System::new(),
            bootsel_pressed: false,
            usb_attached: false,
            circuit: None,
        }
    }

    /// Wrap an already-initialized `Rp2040System` in a Pico board profile.
    /// Used by CLI modes (BMP remote) that take ownership of the SoC
    /// temporarily and need to return it to a board wrapper afterwards.
    pub fn from_soc(system: Rp2040System) -> Self {
        Self {
            system,
            bootsel_pressed: false,
            usb_attached: false,
            circuit: None,
        }
    }

    // --- Pico-specific queries ---

    /// Query LED state. On Pico, the LED is directly connected to GPIO25.
    /// Returns post-step observation (may be stale between steps).
    pub fn led_on(&self) -> bool {
        self.system.resolved_gpio.is_output_high(LED_GPIO)
    }

    /// Query BOOTSEL button state.
    /// Phase D: stored boolean only, no SoC-visible effect.
    /// QSPI_SS impact and USB boot mode deferred to Phase I.
    pub fn bootsel_pressed(&self) -> bool {
        self.bootsel_pressed
    }

    /// Query USB attach state.
    pub fn usb_attached(&self) -> bool {
        self.usb_attached
    }

    // --- Pico-specific setters ---

    /// Set BOOTSEL button state.
    /// Phase D: stored boolean only, no SoC-visible effect.
    pub fn set_bootsel(&mut self, pressed: bool) {
        self.bootsel_pressed = pressed;
    }

    /// Set USB attach state. On Pico, VBUS sense is on GPIO24.
    /// Eagerly propagates to SoC via board GPIO input injection.
    pub fn set_usb_attached(&mut self, attached: bool) {
        self.usb_attached = attached;
        let mask = 1u32 << VBUS_SENSE_GPIO;
        let value = if attached { mask } else { 0 };
        self.system.update_board_gpio_input(mask, value);
    }

    // --- Circuit management ---

    /// Load an external circuit from a graph definition.
    ///
    /// Compiles the graph, sets circuit GPIO input from button states,
    /// and synchronizes LED states from current SoC pin levels.
    ///
    /// On success, replaces any previously loaded circuit.
    /// On failure, the previous circuit (if any) is preserved.
    pub fn load_circuit(&mut self, graph: &CircuitGraph) -> Result<(), PicoCircuitError> {
        let mut circuit = ExternalCircuit::new(graph)?;
        let input = circuit.compute_gpio_input();
        self.system.set_circuit_gpio_input(input);
        circuit.propagate_output(u64::from(self.system.pin_levels()));
        self.circuit = Some(circuit);
        Ok(())
    }

    /// Unload the current external circuit, resetting circuit GPIO input to 0.
    pub fn unload_circuit(&mut self) {
        self.circuit = None;
        self.system.set_circuit_gpio_input(0);
    }

    /// Press a button in the external circuit.
    ///
    /// Updates the button state and immediately propagates to SoC GPIO input.
    /// LED observer states are updated on the next `step_one()` call.
    pub fn press_button(&mut self, device_index: usize) -> Result<(), PicoCircuitError> {
        let circuit = self
            .circuit
            .as_mut()
            .ok_or(PicoCircuitError::NoCircuitLoaded)?;
        circuit.set_button(device_index, true)?;
        self.system
            .set_circuit_gpio_input(circuit.compute_gpio_input());
        Ok(())
    }

    /// Release a button in the external circuit.
    ///
    /// Updates the button state and immediately propagates to SoC GPIO input.
    /// LED observer states are updated on the next `step_one()` call.
    pub fn release_button(&mut self, device_index: usize) -> Result<(), PicoCircuitError> {
        let circuit = self
            .circuit
            .as_mut()
            .ok_or(PicoCircuitError::NoCircuitLoaded)?;
        circuit.set_button(device_index, false)?;
        self.system
            .set_circuit_gpio_input(circuit.compute_gpio_input());
        Ok(())
    }

    /// Read-only access to the external circuit, if loaded.
    pub fn circuit(&self) -> Option<&ExternalCircuit> {
        self.circuit.as_ref()
    }

    // --- SoC access ---

    /// Read-only access to the underlying SoC system.
    pub fn soc(&self) -> &Rp2040System {
        &self.system
    }

    /// Mutable access to the underlying SoC system.
    /// Escape hatch: board state consistency is the caller's responsibility.
    pub fn soc_mut(&mut self) -> &mut Rp2040System {
        &mut self.system
    }

    // --- Delegated SoC methods ---

    pub fn load_elf(
        &mut self,
        elf_data: &[u8],
    ) -> Result<essiun_rp2040::elf::ElfLoadResult, essiun_rp2040::elf::ElfError> {
        self.system.load_elf(elf_data)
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

    /// Inject test/CLI GPIO input. Does NOT conflict with board-level or
    /// circuit-level GPIO input (separate layers, OR-merged).
    pub fn set_gpio_input(&mut self, value: u32) {
        self.system.set_gpio_input(value);
    }
}

impl Default for PicoSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl essiun_core::board::BoardSystem for PicoSystem {
    fn load_elf(&mut self, data: &[u8]) -> Result<essiun_core::board::LoadResult, String> {
        let result = self.system.load_elf(data).map_err(|e| format!("{e:?}"))?;
        Ok(essiun_core::board::LoadResult {
            segments_loaded: result.segments_loaded,
            bytes_loaded: result.bytes_loaded,
            entry_point: result.entry_point,
        })
    }

    fn step_one(&mut self) -> bool {
        PicoSystem::step_one(self).is_some()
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

    fn current_tick(&self) -> Tick {
        self.system.current_tick
    }

    fn sys_clk_hz(&self) -> u64 {
        125_000_000
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.periph.uart0.drain_tx(),
            1 => self.system.periph.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> essiun_core::board::LedStates {
        essiun_core::board::LedStates::Single { on: self.led_on() }
    }

    fn gpio_output_state(&self) -> essiun_core::board::GpioSnapshot {
        essiun_core::board::GpioSnapshot::<u32> {
            output: self.system.resolved_gpio.out(),
            output_enable: self.system.resolved_gpio.oe(),
            pin_count: 30,
        }
        .into()
    }

    fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    fn profile_json(&self) -> String {
        self.system.profile.to_json()
    }

    fn board_name(&self) -> &'static str {
        // UI-5: canonical selector string matching WebSystem::create.
        "pico"
    }

    fn cpu_registers(&self) -> Box<dyn essiun_core::board::Registers> {
        self.system.cpu_registers()
    }

    fn read_memory(&self, addr: u64, width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }

    fn rtt_capability(&mut self) -> Option<essiun_core::rtt_poller::RttCapability<'_>> {
        // UI-4.5 (c): scan window + accessor advertised together.
        // RP2040 SRAM: 264 KB at 0x2000_0000 (datasheet §2.1);
        // `Rp2040System` implements RttMemory via the DebugTarget blanket impl.
        Some(essiun_core::rtt_poller::RttCapability {
            scan_range: essiun_core::rtt_poller::RttScanRange::rp2040(),
            memory: &mut self.system,
        })
    }
}

impl essiun_core::board::BoardControl for PicoSystem {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        match index {
            0 => self.system.periph.uart0.inject_rx(byte),
            1 => self.system.periph.uart1.inject_rx(byte),
            _ => {}
        }
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> essiun_core::board::UartRxAccept {
        self.system.push_uart_rx_paced(index, byte)
    }

    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        self.system.set_uart_rx_baud_override(index, baud);
    }
}
