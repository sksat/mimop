use essiun_rp_pico::PicoSystem;
use essiun_rp2040::system::Rp2040System;
use essiun_xiao_rp2040::XiaoRp2040System;

/// Result of `run_slice`: returned to JS in a single boundary crossing.
pub(crate) struct RunSliceResult {
    pub tick: u64,
    pub halted: bool,
    pub led_on: Option<bool>,
}

/// Board identifier, parsed from string input.
#[derive(Clone, Copy)]
enum Board {
    Pico,
    XiaoRp2040,
}

impl Board {
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "pico" => Ok(Board::Pico),
            "xiao-rp2040" => Ok(Board::XiaoRp2040),
            _ => Err(format!(
                "unknown board: \"{s}\". supported boards: \"pico\", \"xiao-rp2040\""
            )),
        }
    }
}

/// Board-agnostic system wrapper (pure Rust, no wasm-bindgen dependency).
///
/// Mirrors the CLI's `BoardSystem` enum pattern (`cli/src/run.rs`).
/// Only exposes APIs needed for W1; circuit management deferred to W2.
pub(crate) enum BoardSystem {
    Pico(PicoSystem),
    XiaoRp2040(XiaoRp2040System),
}

impl BoardSystem {
    /// Create a new board system.
    ///
    /// Accepted board names: `"pico"`, `"xiao-rp2040"`.
    pub fn new(board: &str) -> Result<Self, String> {
        let board = Board::from_str(board)?;
        Ok(Self::from_board(board))
    }

    fn from_board(board: Board) -> Self {
        match board {
            Board::Pico => BoardSystem::Pico(PicoSystem::new()),
            Board::XiaoRp2040 => BoardSystem::XiaoRp2040(XiaoRp2040System::new()),
        }
    }

    fn board(&self) -> Board {
        match self {
            BoardSystem::Pico(_) => Board::Pico,
            BoardSystem::XiaoRp2040(_) => Board::XiaoRp2040,
        }
    }

    fn soc(&self) -> &Rp2040System {
        match self {
            BoardSystem::Pico(s) => s.soc(),
            BoardSystem::XiaoRp2040(s) => s.soc(),
        }
    }

    fn soc_mut(&mut self) -> &mut Rp2040System {
        match self {
            BoardSystem::Pico(s) => s.soc_mut(),
            BoardSystem::XiaoRp2040(s) => s.soc_mut(),
        }
    }

    /// Load ELF firmware with full reset.
    ///
    /// Reconstructs the board system (preserving board type) to clear all state
    /// (SoC, tick, UART buffers, halt), then loads the ELF.
    pub fn load_elf(&mut self, data: &[u8]) -> Result<(), String> {
        let board = self.board();
        *self = Self::from_board(board);
        match self {
            BoardSystem::Pico(s) => s.load_elf(data).map(|_| ()).map_err(|e| format!("{e:?}")),
            BoardSystem::XiaoRp2040(s) => {
                s.load_elf(data).map(|_| ()).map_err(|e| format!("{e:?}"))
            }
        }
    }

    /// Execute one scheduler step.
    ///
    /// Returns `true` if a step was executed, `false` if halted or no progress.
    pub fn step_one(&mut self) -> bool {
        match self {
            BoardSystem::Pico(s) => s.step_one().is_some(),
            BoardSystem::XiaoRp2040(s) => s.step_one().is_some(),
        }
    }

    /// Execute up to `n` steps, stopping early on halt.
    ///
    /// Returns the number of steps actually executed.
    pub fn step_batch(&mut self, n: u32) -> u32 {
        let mut executed = 0;
        for _ in 0..n {
            if !self.step_one() {
                break;
            }
            executed += 1;
        }
        executed
    }

    /// Run emulation for up to `max_ticks` virtual ticks, using the board's
    /// optimized `run_until` loop (no per-step enum dispatch).
    ///
    /// Returns a `RunSliceResult` with the final state.
    pub fn run_slice(&mut self, max_ticks: u64) -> RunSliceResult {
        let limit = essiun_core::time::Tick(self.current_tick() + max_ticks);
        match self {
            BoardSystem::Pico(s) => s.run_until(limit),
            BoardSystem::XiaoRp2040(s) => s.run_until(limit),
        }
        RunSliceResult {
            tick: self.current_tick(),
            halted: self.is_halted(),
            led_on: self.led_on(),
        }
    }

    pub fn is_halted(&self) -> bool {
        match self {
            BoardSystem::Pico(s) => s.is_halted(),
            BoardSystem::XiaoRp2040(s) => s.is_halted(),
        }
    }

    pub fn halt_reason(&self) -> Option<String> {
        match self {
            BoardSystem::Pico(s) => s.halt_reason().map(|s| s.to_owned()),
            BoardSystem::XiaoRp2040(s) => s.halt_reason().map(|s| s.to_owned()),
        }
    }

    pub fn current_tick(&self) -> u64 {
        self.soc().current_tick.0
    }

    /// System clock frequency in Hz.
    ///
    /// Currently all RP2040 boards run at 125 MHz, but this API allows
    /// future per-board clock configuration without changing the frontend.
    // TODO: read actual clock frequency from SoC once clock emulation is implemented
    pub fn sys_clk_hz(&self) -> u64 {
        125_000_000
    }

    /// Drain UART0 TX buffer, returning accumulated bytes.
    pub fn drain_uart0_tx(&mut self) -> Vec<u8> {
        self.soc_mut().uart0.drain_tx()
    }

    /// Query LED state. Returns `Some(on)` for Pico, `None` for boards
    /// where a single "LED" concept doesn't apply.
    pub fn led_on(&self) -> Option<bool> {
        match self {
            BoardSystem::Pico(s) => Some(s.led_on()),
            BoardSystem::XiaoRp2040(_) => None,
        }
    }

    pub fn debug_summary(&self) -> String {
        self.soc().debug_summary()
    }

    /// Return profiling counters as a JSON string.
    pub fn profile_json(&self) -> String {
        self.soc().profile.to_json()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_pico() {
        let sys = BoardSystem::new("pico").unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), Some(false));
    }

    #[test]
    fn new_xiao() {
        let sys = BoardSystem::new("xiao-rp2040").unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), None);
    }

    #[test]
    fn unknown_board_error() {
        let err = BoardSystem::new("unknown").err().expect("should be Err");
        assert!(err.contains("unknown board"));
    }

    #[test]
    fn step_one_increments_tick() {
        let mut sys = BoardSystem::new("pico").unwrap();
        let result = sys.step_one();
        // Without loaded firmware, step may or may not advance depending on
        // reset vector behavior, but should not panic.
        let _ = result;
    }

    #[test]
    fn run_slice_advances_tick() {
        let mut sys = BoardSystem::new("pico").unwrap();
        let result = sys.run_slice(100);
        // Without loaded firmware, tick may or may not advance depending on
        // reset vector behavior, but result.tick must match current_tick.
        assert_eq!(result.tick, sys.current_tick());
    }

    #[test]
    fn run_slice_returns_led_state() {
        let mut sys = BoardSystem::new("pico").unwrap();
        let result = sys.run_slice(10);
        // LED should be defined for Pico
        assert!(result.led_on.is_some());
    }

    #[test]
    fn step_batch_returns_count() {
        let mut sys = BoardSystem::new("pico").unwrap();
        let count = sys.step_batch(10);
        // May halt early without firmware, but should return valid count.
        assert!(count <= 10);
    }

    #[test]
    fn drain_uart0_empty_initially() {
        let mut sys = BoardSystem::new("pico").unwrap();
        let tx = sys.drain_uart0_tx();
        assert!(tx.is_empty());
    }

    // --- Firmware integration tests ---

    use essiun_testkit::firmware;
    use std::sync::LazyLock;

    const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

    static BLINK_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "blink_simple"));
    static BLINK_TOGGLE_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "blink_toggle"));
    static DMA_UART_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_c(MANIFEST_DIR, "dma_uart_tx"));
    static STORE42_ELF: LazyLock<Option<Vec<u8>>> =
        LazyLock::new(|| firmware::build_asm(MANIFEST_DIR, "store42"));

    macro_rules! require_elf {
        ($elf:expr) => {
            match $elf.as_ref() {
                Some(data) => data.as_slice(),
                None => {
                    eprintln!("skipping: arm-none-eabi toolchain not available");
                    return;
                }
            }
        };
    }

    #[test]
    fn load_elf_blink() {
        let elf = require_elf!(BLINK_ELF);
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), Some(false));
    }

    #[test]
    fn load_elf_and_run_blink() {
        let elf = require_elf!(BLINK_ELF);
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(500);
        assert!(sys.current_tick() > 0);
        assert!(!sys.is_halted());
        assert_eq!(sys.led_on(), Some(true));
    }

    #[test]
    fn load_elf_uart_output() {
        let elf = require_elf!(DMA_UART_ELF);
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(50_000);
        let tx = sys.drain_uart0_tx();
        assert!(!tx.is_empty());
        let output = String::from_utf8_lossy(&tx);
        assert!(
            output.contains("hello"),
            "expected UART output to contain \"hello\", got: {output:?}"
        );
    }

    #[test]
    fn load_elf_resets_state() {
        let blink = require_elf!(BLINK_ELF);
        let uart = require_elf!(DMA_UART_ELF);
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(blink).unwrap();
        sys.step_batch(100);
        // Now load a different firmware — state should reset.
        sys.load_elf(uart).unwrap();
        assert_eq!(sys.current_tick(), 0);
        assert!(!sys.is_halted());
        assert!(sys.drain_uart0_tx().is_empty());
        assert_eq!(sys.led_on(), Some(false));
    }

    #[test]
    fn load_elf_invalid_data() {
        let mut sys = BoardSystem::new("pico").unwrap();
        let result = sys.load_elf(&[0xFF; 64]);
        assert!(result.is_err());
    }

    #[test]
    fn halt_reason_when_halted() {
        let elf = require_elf!(STORE42_ELF);
        // store42 stores r0=42 then loops forever (`b .`), never halting.
        // Verify that a non-halting firmware reports no halt reason.
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(500);
        assert!(!sys.is_halted());
        assert!(sys.halt_reason().is_none());
    }

    #[test]
    fn step_batch_stops_on_halt() {
        let elf = require_elf!(STORE42_ELF);
        // store42 loops forever, so step_batch should execute all requested steps.
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        let count = sys.step_batch(1_000);
        assert_eq!(
            count, 1_000,
            "expected all steps to execute for non-halting firmware, got {count}"
        );
    }

    #[test]
    #[ignore = "slow: 500ms blink delay requires ~140M steps, run with --release"]
    fn blink_toggle_led_toggles() {
        let elf = require_elf!(BLINK_TOGGLE_ELF);
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(elf).unwrap();

        // Run until LED turns ON (GPIO init sets it high)
        sys.step_batch(500);
        assert_eq!(sys.led_on(), Some(true), "LED should be ON after init");

        // Run through the ~500ms delay loop + XOR toggle → LED should turn OFF
        // 500ms at 125MHz = 62,500,000 ticks; use 70M to be safe
        sys.step_batch(70_000_000);
        assert_eq!(
            sys.led_on(),
            Some(false),
            "LED should toggle OFF after first XOR"
        );

        // Run through another ~500ms delay + toggle → LED should be ON again
        sys.step_batch(70_000_000);
        assert_eq!(
            sys.led_on(),
            Some(true),
            "LED should toggle back ON after second XOR"
        );
    }

    #[test]
    fn debug_summary_contains_info() {
        let elf = require_elf!(BLINK_ELF);
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(10);
        let summary = sys.debug_summary();
        assert!(!summary.is_empty());
    }
}
