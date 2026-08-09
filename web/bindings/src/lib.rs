mod bridge;

use bridge::{RttState, WebSystem};
use wasm_bindgen::prelude::*;

/// Browser-facing emulator bridge.
///
/// Thin `#[wasm_bindgen]` wrapper over `WebSystem` (pure Rust).
/// All logic lives in `bridge.rs`; this file only handles JS type conversion.
///
/// RTT state is held alongside `WebSystem` (RTT polling needs split borrows
/// of the board and the poller).
#[wasm_bindgen]
pub struct EmulatorBridge {
    system: WebSystem,
    rtt_state: Option<RttState>,
}

#[wasm_bindgen]
impl EmulatorBridge {
    /// Create a new emulator for the given board.
    ///
    /// Accepted board names: `"pico"`, `"pico2"`, `"xiao-rp2040"`,
    /// `"xiao-rp2350"`, `"arduino-uno"`.
    #[wasm_bindgen(constructor)]
    pub fn new(board: &str) -> Result<EmulatorBridge, JsValue> {
        console_error_panic_hook::set_once();
        WebSystem::new(board)
            .map(|system| EmulatorBridge {
                system,
                rtt_state: None,
            })
            .map_err(|e| JsValue::from_str(&e))
    }

    /// Load ELF firmware with full reset.
    ///
    /// Reconstructs the board (preserving board type), clearing all SoC state,
    /// tick counter, UART buffers, halt status, and RTT state before loading.
    /// For RP2040 boards, initializes RTT poller and optional defmt decoder.
    pub fn load_elf(&mut self, data: &[u8]) -> Result<(), JsValue> {
        // Reset RTT state before board reconstruction.
        self.rtt_state = None;

        self.system
            .load_elf(data)
            .map_err(|e| JsValue::from_str(&e))?;

        // Initialize RTT state if the ELF has RTT/defmt markers. UI-4.5: hand
        // `from_elf` the board's SoC-specific SRAM window so the poller no
        // longer silently drops RTT buffers placed in the RP2350 upper SRAM
        // half. UI-4.5 (b): the window is an `RttScanRange`, so the
        // `_SEGGER_RTT` address stays `from_elf`'s business.
        //
        // UI-4.5 (c): the window comes from the board's single RTT
        // capability, so "the board says it has RTT but we skipped the
        // poller anyway" is no longer reachable. `scan_range` is `Copy`,
        // so the capability's `&mut` borrow of `self.system` ends on this
        // statement and the accessor half (unused at load time) is dropped.
        let scan_range = self.system.rtt_capability().map(|cap| cap.scan_range);
        if let Some(range) = scan_range {
            self.rtt_state = RttState::from_elf(data, range);
        }

        Ok(())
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
    /// When RTT is active, the batch is split at RTT_POLL_INTERVAL boundaries
    /// to poll RTT data at regular virtual-time intervals (tick-based, not
    /// wall-clock). This ensures RTT ring buffers don't overflow at high speed.
    pub fn run_slice(&mut self, max_ticks: f64) -> f64 {
        let max_ticks = max_ticks as u64;
        let end_tick = self.system.current_tick() + max_ticks;

        if self.rtt_state.is_some() {
            // RTT active: split into sub-slices at poll boundaries.
            loop {
                let next_poll = self
                    .rtt_state
                    .as_ref()
                    .map(|r| r.next_poll_tick)
                    .unwrap_or(end_tick);
                let next_stop = end_tick.min(next_poll);
                let sub_ticks = next_stop.saturating_sub(self.system.current_tick());
                if sub_ticks > 0 {
                    self.system.run_slice(sub_ticks);
                }

                // Poll RTT if due.
                let current = self.system.current_tick();
                if let Some(ref mut rtt) = self.rtt_state
                    && current >= rtt.next_poll_tick
                {
                    if let Some(mem) = self.system.rtt_memory() {
                        rtt.poll(mem);
                    }
                    rtt.next_poll_tick = current + bridge::RTT_POLL_INTERVAL;
                }

                if self.system.current_tick() >= end_tick || self.system.is_halted() {
                    break;
                }
            }
            // Final poll: capture RTT data written just before halt or end-of-slice.
            if let Some(ref mut rtt) = self.rtt_state
                && let Some(mem) = self.system.rtt_memory()
            {
                rtt.poll(mem);
            }
        } else {
            // No RTT: single slice (no overhead).
            self.system.run_slice(max_ticks);
        }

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
    ///
    /// Kept as a back-compat wrapper on top of the general
    /// [`Self::push_uart_rx`] added in UI-7 so existing callers keep
    /// working while new consumers can address UART1 (and future ports).
    pub fn push_uart0_rx(&mut self, byte: u8) {
        self.system.push_uart_rx(0, byte);
    }

    /// UI-7: inject a byte into the specified UART's RX FIFO.
    ///
    /// `port` is a u8 (Rust) exposed as `u32` on the JS boundary because
    /// wasm-bindgen prefers 32-bit ints. Out-of-`u8`-range values from
    /// JS are silently ignored so the worker layer stays authoritative
    /// about validation/warning surfacing. Board-level dispatch (see
    /// `BoardControl::push_uart_rx`) also silently drops unknown ports
    /// — matches the "no-panic, no-crash" contract for external input.
    pub fn push_uart_rx(&mut self, port: u32, byte: u8) {
        if let Ok(p) = u8::try_from(port) {
            self.system.push_uart_rx(p, byte);
        }
    }

    /// Drain UART0 TX buffer as a UTF-8 string (lossy conversion).
    ///
    /// Non-UTF-8 bytes are replaced with U+FFFD.
    pub fn drain_uart0_tx_string(&mut self) -> String {
        String::from_utf8_lossy(&self.system.drain_uart0_tx()).into_owned()
    }

    /// Explicitly poll RTT. Call after step_one() / step_batch() to capture
    /// RTT data written during the step (run_slice polls automatically).
    pub fn poll_rtt(&mut self) {
        if let Some(ref mut rtt) = self.rtt_state
            && let Some(mem) = self.system.rtt_memory()
        {
            rtt.poll(mem);
        }
    }

    /// Drain buffered RTT output as a string.
    ///
    /// Returns empty string if no RTT data available.
    /// RTT polling happens automatically inside `run_slice()` at tick-based
    /// intervals, so this only drains the buffer.
    pub fn drain_rtt_string(&mut self) -> String {
        self.rtt_state
            .as_mut()
            .map(|r| r.drain_output())
            .unwrap_or_default()
    }

    /// Whether RTT is active (RP2040 board with firmware loaded).
    pub fn has_rtt(&self) -> bool {
        self.rtt_state.is_some()
    }

    /// Whether this is an RP2040 board (RTT-capable).
    pub fn is_rp2040(&self) -> bool {
        self.system.has_rtt()
    }

    /// Whether defmt decoding is active (ELF had defmt metadata).
    pub fn has_defmt(&self) -> bool {
        self.rtt_state
            .as_ref()
            .map(|r| r.has_defmt())
            .unwrap_or(false)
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

    /// DMA controller state as a JSON string. Default `"{}"` for boards
    /// without a DMA exporter (AVR, RP2040 today). RP2350 boards return
    /// the 16-channel + IRQ schema; consumers parse with `JSON.parse`.
    pub fn dma_snapshot_json(&self) -> String {
        self.system.dma_snapshot_json()
    }

    /// PIO state as a JSON string. Default `"{}"` for boards without a
    /// PIO exporter. RP2350 boards return the 3 blocks × 4 SM schema;
    /// `instr_mem` is intentionally not included.
    pub fn pio_snapshot_json(&self) -> String {
        self.system.pio_snapshot_json()
    }

    /// UI-5: integrated debug snapshot envelope as a JSON string. The
    /// envelope merges `profile` + `dma` + `pio` + `cpu` +
    /// `capabilities` under a `schema_version` gate, produced by
    /// `essiun_core::board::BoardSystem::snapshot_all_json`. Worker
    /// throttles calls via a subscribe/unsubscribe protocol; it is not
    /// a hot path.
    pub fn snapshot_all_json(&self) -> String {
        self.system.snapshot_all_json()
    }

    /// UI-6: GPIO output snapshot as a JSON string. See
    /// [`crate::bridge::WebSystem::gpio_snapshot_json`] for the schema.
    ///
    /// Split-word (`outputLo` / `outputHi`) because JS bitwise operators
    /// are 32-bit. The worker calls this only when it's about to post a
    /// `state` / `step_done` event (~20 Hz max), so the JSON build cost
    /// stays negligible even in unlimited speed mode.
    pub fn gpio_snapshot_json(&self) -> String {
        self.system.gpio_snapshot_json()
    }
}
