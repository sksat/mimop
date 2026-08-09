//! Seeeduino XIAO RP2040 board profile for the essiun RP2040 emulator.
//!
//! This crate provides `XiaoRp2040System`, a board-level wrapper around `Rp2040System`
//! with XIAO-specific fixed wiring: 3-color LED (active-low) on GPIO17/16/25,
//! NeoPixel on GPIO11(power)/GPIO12(data), 14-pin header mapping, and BOOTSEL state.
//!
//! Runtime behavior (LED observation, NeoPixel state) is owned by `XiaoRp2040System`,
//! NOT by the shared `BoardMeta` trait — different boards implement these
//! differently (e.g., Pico has single LED on GPIO25, XIAO has 3 + NeoPixel).

pub use essiun_circuit as circuit;
pub use essiun_core::time::Tick;
pub use essiun_rp2040 as rp2040;

use essiun_circuit::compile::CompileError;
use essiun_circuit::graph::CircuitGraph;
use essiun_circuit::runtime::{ExternalCircuit, RuntimeError};
use essiun_rp2040::board::{BoardMeta, PinFunction, PinMapping};
use essiun_rp2040::system::Rp2040System;

// --- XIAO RP2040 constants ---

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

// --- XiaoRp2040Meta: static board metadata ---

/// Static metadata for the Seeeduino XIAO RP2040 board.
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

// --- XiaoRp2040System error types ---

/// Error from circuit-related operations on XiaoRp2040System.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XiaoRp2040CircuitError {
    /// No circuit is currently loaded.
    NoCircuitLoaded,
    /// Circuit compilation failed.
    Compile(CompileError),
    /// Runtime operation failed on the loaded circuit.
    Runtime(RuntimeError),
}

impl From<CompileError> for XiaoRp2040CircuitError {
    fn from(e: CompileError) -> Self {
        XiaoRp2040CircuitError::Compile(e)
    }
}

impl From<RuntimeError> for XiaoRp2040CircuitError {
    fn from(e: RuntimeError) -> Self {
        XiaoRp2040CircuitError::Runtime(e)
    }
}

// --- XiaoRp2040System: board-level runtime wrapper ---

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
    circuit: Option<ExternalCircuit>,
}

impl XiaoRp2040System {
    pub fn new() -> Self {
        Self {
            system: Rp2040System::new(),
            bootsel_pressed: false,
            circuit: None,
        }
    }

    // --- XIAO-specific queries ---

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
    /// Phase M: stored boolean only, no SoC-visible effect.
    pub fn bootsel_pressed(&self) -> bool {
        self.bootsel_pressed
    }

    // --- XIAO-specific setters ---

    /// Set BOOTSEL button state.
    /// Phase M: stored boolean only, no SoC-visible effect.
    pub fn set_bootsel(&mut self, pressed: bool) {
        self.bootsel_pressed = pressed;
    }

    // --- Circuit management ---

    /// Load an external circuit from a graph definition.
    ///
    /// Compiles the graph, sets circuit GPIO input from button states,
    /// and synchronizes LED states from current SoC pin levels.
    ///
    /// On success, replaces any previously loaded circuit.
    /// On failure, the previous circuit (if any) is preserved.
    pub fn load_circuit(&mut self, graph: &CircuitGraph) -> Result<(), XiaoRp2040CircuitError> {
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
    pub fn press_button(&mut self, device_index: usize) -> Result<(), XiaoRp2040CircuitError> {
        let circuit = self
            .circuit
            .as_mut()
            .ok_or(XiaoRp2040CircuitError::NoCircuitLoaded)?;
        circuit.set_button(device_index, true)?;
        self.system
            .set_circuit_gpio_input(circuit.compute_gpio_input());
        Ok(())
    }

    /// Release a button in the external circuit.
    pub fn release_button(&mut self, device_index: usize) -> Result<(), XiaoRp2040CircuitError> {
        let circuit = self
            .circuit
            .as_mut()
            .ok_or(XiaoRp2040CircuitError::NoCircuitLoaded)?;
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

    /// Inject test/CLI GPIO input. Does NOT conflict with circuit-level
    /// GPIO input (separate layers, OR-merged).
    pub fn set_gpio_input(&mut self, value: u32) {
        self.system.set_gpio_input(value);
    }
}

impl Default for XiaoRp2040System {
    fn default() -> Self {
        Self::new()
    }
}

impl essiun_core::board::BoardSystem for XiaoRp2040System {
    fn load_elf(&mut self, data: &[u8]) -> Result<essiun_core::board::LoadResult, String> {
        let result = self.system.load_elf(data).map_err(|e| format!("{e:?}"))?;
        Ok(essiun_core::board::LoadResult {
            segments_loaded: result.segments_loaded,
            bytes_loaded: result.bytes_loaded,
            entry_point: result.entry_point,
        })
    }

    fn step_one(&mut self) -> bool {
        XiaoRp2040System::step_one(self).is_some()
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
        essiun_core::board::LedStates::Rgb {
            red: self.led_red_on(),
            green: self.led_green_on(),
            blue: self.led_blue_on(),
        }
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
        "xiao-rp2040"
    }

    fn cpu_registers(&self) -> Box<dyn essiun_core::board::Registers> {
        self.system.cpu_registers()
    }

    fn read_memory(&self, addr: u64, width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }

    fn rtt_capability(&mut self) -> Option<essiun_core::rtt_poller::RttCapability<'_>> {
        // UI-4.5 (c): scan window + accessor advertised together. XIAO
        // RP2040 inherits the RP2040 SRAM geometry (264 KB at 0x2000_0000);
        // `Rp2040System` implements RttMemory via the DebugTarget blanket impl.
        Some(essiun_core::rtt_poller::RttCapability {
            scan_range: essiun_core::rtt_poller::RttScanRange::rp2040(),
            memory: &mut self.system,
        })
    }
}

impl essiun_core::board::BoardControl for XiaoRp2040System {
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
