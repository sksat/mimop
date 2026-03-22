//! Board-level observation API for multi-architecture support.
//!
//! `BoardSystem` trait defines the common interface shared by CLI, WASM bridge,
//! and test harnesses. SoC internals are not exposed — only observable state.
//! See DESIGN.md §10.3.

use crate::time::Tick;

/// Board-level system trait.
///
/// Implementors: `PicoSystem`, `XiaoRp2040System`, (future) `ArduinoUnoSystem`.
/// SoC-specific internals (`soc()`, `soc_mut()`) are NOT part of this trait.
pub trait BoardSystem {
    /// Load ELF firmware.
    ///
    /// Parses the ELF, writes segments to memory, and sets the entry point.
    /// Architecture detection (EM_ARM / EM_AVR) is the implementor's responsibility.
    ///
    /// Note: callers that need a full state reset (tick, peripherals, halt flag)
    /// should reconstruct the board system before calling this method, as the
    /// current RP2040 implementations do not reset SoC state internally.
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String>;

    /// Execute one scheduler step. Returns `true` if progress was made.
    fn step_one(&mut self) -> bool;

    /// Run until the given tick limit. Stops early on halt.
    fn run_until(&mut self, limit: Tick);

    /// Whether the system has halted.
    fn is_halted(&self) -> bool;

    /// Halt reason, if halted.
    fn halt_reason(&self) -> Option<&str>;

    /// Current virtual tick.
    fn current_tick(&self) -> Tick;

    /// System clock frequency in Hz. RP2040: 125MHz, ATmega328P: 16MHz.
    fn sys_clk_hz(&self) -> u64;

    /// Drain UART TX buffer. `index` selects the port.
    /// RP2040: 0=UART0, 1=UART1. ATmega328P: 0=USART0.
    /// Out-of-range index returns an empty Vec.
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8>;

    /// Query LED states. Board-dependent LED configuration.
    fn led_states(&self) -> LedStates;

    /// GPIO output state snapshot (MCU pin number basis).
    fn gpio_output_state(&self) -> GpioSnapshot;

    /// Debug summary string (register dump, etc.). Format is architecture-dependent.
    fn debug_summary(&self) -> String;

    /// Profiling counters as a JSON string. Format is SoC-dependent.
    fn profile_json(&self) -> String;
}

/// Firmware load result. Architecture-independent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadResult {
    /// Number of segments loaded.
    pub segments_loaded: usize,
    /// Total bytes loaded.
    pub bytes_loaded: usize,
    /// Entry point address. ARM: reset vector, AVR: 0x0000.
    pub entry_point: u32,
}

/// GPIO output state snapshot. MCU pin number-based bitmask.
///
/// Board pin numbers (D0-D13, etc.) are mapped by the board crate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpioSnapshot {
    /// Output value bitmask (bit N = GPIO N output level).
    pub output: u32,
    /// Output enable bitmask (bit N = GPIO N is output mode).
    pub output_enable: u32,
    /// Number of GPIO pins on this SoC. RP2040: 30, ATmega328P: 23.
    pub pin_count: u8,
}

/// Board control API for external input injection.
///
/// Separate from `BoardSystem` (observation-only) to maintain clear responsibility.
/// CLI and WASM bridge use this to inject UART RX data, button presses, etc.
pub trait BoardControl {
    /// Inject a byte into UART RX. `index` selects the port (same as `drain_uart_tx`).
    fn push_uart_rx(&mut self, index: u8, byte: u8);
}

/// LED state. Represents board-specific LED configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedStates {
    /// No user-visible LEDs on this board.
    None,
    /// Single on/off LED (Pico: GPIO25, Arduino UNO: D13/PB5).
    Single { on: bool },
    /// RGB LED, each channel on/off (XIAO RP2040: GPIO17/16/25, active-low).
    Rgb { red: bool, green: bool, blue: bool },
}
