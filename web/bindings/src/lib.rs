mod bridge;

use bridge::BoardSystem;
use wasm_bindgen::prelude::*;

/// Browser-facing emulator bridge.
///
/// Thin `#[wasm_bindgen]` wrapper over `BoardSystem` (pure Rust).
/// All logic lives in `bridge.rs`; this file only handles JS type conversion.
#[wasm_bindgen]
pub struct EmulatorBridge {
    system: BoardSystem,
}

#[wasm_bindgen]
impl EmulatorBridge {
    /// Create a new emulator for the given board.
    ///
    /// Accepted board names: `"pico"`, `"xiao-rp2040"`.
    #[wasm_bindgen(constructor)]
    pub fn new(board: &str) -> Result<EmulatorBridge, JsValue> {
        console_error_panic_hook::set_once();
        BoardSystem::new(board)
            .map(|system| EmulatorBridge { system })
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Load ELF firmware with full reset.
    ///
    /// Reconstructs the board (preserving board type), clearing all SoC state,
    /// tick counter, UART buffers, and halt status before loading.
    pub fn load_elf(&mut self, data: &[u8]) -> Result<(), JsValue> {
        self.system
            .load_elf(data)
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Execute one scheduler step.
    ///
    /// Returns `true` if a step was executed, `false` if halted or no progress.
    pub fn step_one(&mut self) -> bool {
        self.system.step_one()
    }

    /// Execute up to `n` steps, stopping early on halt.
    ///
    /// Returns the number of steps actually executed.
    pub fn step_batch(&mut self, n: u32) -> u32 {
        self.system.step_batch(n)
    }

    /// Run emulation for up to `max_ticks` virtual ticks using the board's
    /// optimized loop. Returns the current tick after execution (as f64).
    ///
    /// Use `is_halted()` and `led_on()` to read post-slice state.
    /// This avoids heap-allocating a result struct on every iteration.
    pub fn run_slice(&mut self, max_ticks: f64) -> f64 {
        self.system.run_slice(max_ticks as u64);
        self.system.current_tick() as f64
    }

    /// Whether the CPU has halted (BKPT, undefined instruction, etc.).
    pub fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    /// Reason for halt, if halted.
    pub fn halt_reason(&self) -> Option<String> {
        self.system.halt_reason()
    }

    /// Current virtual tick count (as f64 for JS Number compatibility).
    ///
    /// The internal tick is u64 but returned as f64 since JS Number can
    /// represent integers up to 2^53 exactly, which is sufficient for
    /// practical emulation durations.
    pub fn current_tick(&self) -> f64 {
        self.system.current_tick() as f64
    }

    /// Drain UART0 TX buffer, returning accumulated bytes as Uint8Array.
    pub fn drain_uart0_tx(&mut self) -> Vec<u8> {
        self.system.drain_uart0_tx()
    }

    /// Inject a byte into UART0 RX (for terminal input).
    pub fn push_uart0_rx(&mut self, byte: u8) {
        self.system.push_uart0_rx(byte);
    }

    /// Drain UART0 TX buffer as a UTF-8 string (lossy conversion).
    ///
    /// Non-UTF-8 bytes are replaced with U+FFFD.
    pub fn drain_uart0_tx_string(&mut self) -> String {
        String::from_utf8_lossy(&self.system.drain_uart0_tx()).into_owned()
    }

    /// Query LED state. Returns `Some(true/false)` for Pico,
    /// `undefined` for boards without a single LED concept.
    pub fn led_on(&self) -> Option<bool> {
        self.system.led_on()
    }

    /// Query red LED state (XIAO RP2040, active-low GPIO17).
    pub fn led_red_on(&self) -> Option<bool> {
        self.system.led_rgb().map(|(r, _, _)| r)
    }

    /// Query green LED state (XIAO RP2040, active-low GPIO16).
    pub fn led_green_on(&self) -> Option<bool> {
        self.system.led_rgb().map(|(_, g, _)| g)
    }

    /// Query blue LED state (XIAO RP2040, active-low GPIO25).
    pub fn led_blue_on(&self) -> Option<bool> {
        self.system.led_rgb().map(|(_, _, b)| b)
    }

    /// System clock frequency in Hz (as f64 for JS).
    pub fn sys_clk_hz(&self) -> f64 {
        self.system.sys_clk_hz() as f64
    }

    /// Debug summary of current SoC state (PC, tick, halt, UART).
    pub fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    /// Profiling counters as JSON string.
    pub fn profile_json(&self) -> String {
        self.system.profile_json()
    }
}
