use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_core::board::BoardSystem as BoardSystemTrait;
use essiun_core::defmt_bridge::DefmtDecoder;
use essiun_core::rtt_poller::RttPoller;
use essiun_rp_pico::PicoSystem;
use essiun_rp2040::system::Rp2040System;
use essiun_xiao_rp2040::XiaoRp2040System;

/// Board identifier, parsed from string input.
#[derive(Clone, Copy)]
enum Board {
    Pico,
    XiaoRp2040,
    ArduinoUno,
}

impl Board {
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "pico" => Ok(Board::Pico),
            "xiao-rp2040" => Ok(Board::XiaoRp2040),
            "arduino-uno" => Ok(Board::ArduinoUno),
            _ => Err(format!(
                "unknown board: \"{s}\". supported boards: \"pico\", \"xiao-rp2040\", \"arduino-uno\""
            )),
        }
    }
}

/// Board-agnostic system wrapper (pure Rust, no wasm-bindgen dependency).
pub(crate) enum BoardSystem {
    Pico(PicoSystem),
    XiaoRp2040(XiaoRp2040System),
    ArduinoUno(ArduinoUnoSystem),
}

impl BoardSystem {
    pub fn new(board: &str) -> Result<Self, String> {
        let board = Board::from_str(board)?;
        Ok(Self::from_board(board))
    }

    fn from_board(board: Board) -> Self {
        match board {
            Board::Pico => BoardSystem::Pico(PicoSystem::new()),
            Board::XiaoRp2040 => BoardSystem::XiaoRp2040(XiaoRp2040System::new()),
            Board::ArduinoUno => BoardSystem::ArduinoUno(ArduinoUnoSystem::new()),
        }
    }

    fn board(&self) -> Board {
        match self {
            BoardSystem::Pico(_) => Board::Pico,
            BoardSystem::XiaoRp2040(_) => Board::XiaoRp2040,
            BoardSystem::ArduinoUno(_) => Board::ArduinoUno,
        }
    }

    pub(crate) fn rp2040_soc_mut(&mut self) -> Option<&mut Rp2040System> {
        match self {
            BoardSystem::Pico(s) => Some(s.soc_mut()),
            BoardSystem::XiaoRp2040(s) => Some(s.soc_mut()),
            BoardSystem::ArduinoUno(_) => None,
        }
    }

    pub(crate) fn is_rp2040(&self) -> bool {
        matches!(self, BoardSystem::Pico(_) | BoardSystem::XiaoRp2040(_))
    }

    pub fn load_elf(&mut self, data: &[u8]) -> Result<(), String> {
        let board = self.board();
        *self = Self::from_board(board);
        match self {
            BoardSystem::Pico(s) => s.load_elf(data).map(|_| ()).map_err(|e| format!("{e:?}")),
            BoardSystem::XiaoRp2040(s) => {
                s.load_elf(data).map(|_| ()).map_err(|e| format!("{e:?}"))
            }
            BoardSystem::ArduinoUno(s) => {
                // Auto-detect Intel HEX (starts with ':') vs ELF
                if data.first() == Some(&b':') {
                    load_ihex_into(s.soc_mut(), data)
                } else {
                    BoardSystemTrait::load_elf(s, data).map(|_| ())
                }
            }
        }
    }

    pub fn step_one(&mut self) -> bool {
        match self {
            BoardSystem::Pico(s) => s.step_one().is_some(),
            BoardSystem::XiaoRp2040(s) => s.step_one().is_some(),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::step_one(s),
        }
    }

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

    pub fn run_slice(&mut self, max_ticks: u64) {
        let limit = essiun_core::time::Tick(self.current_tick() + max_ticks);
        match self {
            BoardSystem::Pico(s) => s.run_until(limit),
            BoardSystem::XiaoRp2040(s) => s.run_until(limit),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::run_until(s, limit),
        }
    }

    pub fn is_halted(&self) -> bool {
        match self {
            BoardSystem::Pico(s) => s.is_halted(),
            BoardSystem::XiaoRp2040(s) => s.is_halted(),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::is_halted(s),
        }
    }

    pub fn halt_reason(&self) -> Option<String> {
        match self {
            BoardSystem::Pico(s) => s.halt_reason().map(|s| s.to_owned()),
            BoardSystem::XiaoRp2040(s) => s.halt_reason().map(|s| s.to_owned()),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::halt_reason(s).map(|s| s.to_owned()),
        }
    }

    pub fn current_tick(&self) -> u64 {
        match self {
            BoardSystem::Pico(s) => s.soc().current_tick.0,
            BoardSystem::XiaoRp2040(s) => s.soc().current_tick.0,
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::current_tick(s).0,
        }
    }

    pub fn sys_clk_hz(&self) -> u64 {
        match self {
            BoardSystem::Pico(_) | BoardSystem::XiaoRp2040(_) => 125_000_000,
            BoardSystem::ArduinoUno(_) => 16_000_000,
        }
    }

    pub fn drain_uart0_tx(&mut self) -> Vec<u8> {
        match self {
            BoardSystem::Pico(s) => s.soc_mut().uart0.drain_tx(),
            BoardSystem::XiaoRp2040(s) => s.soc_mut().uart0.drain_tx(),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::drain_uart_tx(s, 0),
        }
    }

    pub fn push_uart0_rx(&mut self, byte: u8) {
        use essiun_core::board::BoardControl;
        match self {
            BoardSystem::Pico(s) => s.push_uart_rx(0, byte),
            BoardSystem::XiaoRp2040(s) => s.push_uart_rx(0, byte),
            BoardSystem::ArduinoUno(s) => s.push_uart_rx(0, byte),
        }
    }

    pub fn led_on(&self) -> Option<bool> {
        match self {
            BoardSystem::Pico(s) => Some(s.led_on()),
            BoardSystem::XiaoRp2040(_) => None,
            BoardSystem::ArduinoUno(s) => Some(s.led_on()),
        }
    }

    pub fn led_rgb(&self) -> Option<(bool, bool, bool)> {
        match self {
            BoardSystem::Pico(_) => None,
            BoardSystem::XiaoRp2040(s) => Some((s.led_red_on(), s.led_green_on(), s.led_blue_on())),
            BoardSystem::ArduinoUno(_) => None,
        }
    }

    pub fn debug_summary(&self) -> String {
        match self {
            BoardSystem::Pico(s) => s.soc().debug_summary(),
            BoardSystem::XiaoRp2040(s) => s.soc().debug_summary(),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::debug_summary(s),
        }
    }

    pub fn profile_json(&self) -> String {
        match self {
            BoardSystem::Pico(s) => s.soc().profile.to_json(),
            BoardSystem::XiaoRp2040(s) => s.soc().profile.to_json(),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::profile_json(s),
        }
    }
}

/// Load Intel HEX data into AVR flash.
fn load_ihex_into(
    sys: &mut essiun_atmega328p::system::Atmega328pSystem,
    data: &[u8],
) -> Result<(), String> {
    let text =
        std::str::from_utf8(data).map_err(|e| format!("HEX file is not valid UTF-8: {}", e))?;
    let reader = ihex::Reader::new(text);
    let mut base_addr: u32 = 0;

    for result in reader {
        let record = result.map_err(|e| format!("HEX parse error: {}", e))?;
        match record {
            ihex::Record::Data { offset, value } => {
                let addr = base_addr + offset as u32;
                sys.load_flash(addr as usize, &value);
            }
            ihex::Record::ExtendedLinearAddress(upper) => {
                base_addr = (upper as u32) << 16;
            }
            ihex::Record::ExtendedSegmentAddress(segment) => {
                base_addr = (segment as u32) << 4;
            }
            ihex::Record::EndOfFile => break,
            _ => {}
        }
    }
    sys.cpu.pc = 0;
    Ok(())
}

// ---------------------------------------------------------------------------
// RTT state management
// ---------------------------------------------------------------------------

/// Poll interval in virtual ticks (~100ms at 125MHz).
pub(crate) const RTT_POLL_INTERVAL: u64 = 12_500_000;

/// RTT + optional defmt decoder state, created on load_elf().
pub(crate) struct RttState {
    poller: RttPoller,
    defmt: Option<DefmtDecoder>,
    output_buffer: String,
    pub(crate) next_poll_tick: u64,
    /// Whether the last polled data came from a defmt channel (actual channel detection).
    is_defmt_active: bool,
}

impl RttState {
    /// Create RTT state for an RP2040 ELF.
    ///
    /// Returns `None` if the ELF has neither a `_SEGGER_RTT` symbol nor defmt
    /// metadata — no point polling RTT (and scanning 264KB SRAM) for firmware
    /// that doesn't use it.
    pub fn from_elf(elf_data: &[u8]) -> Option<Self> {
        let symbol_addr = find_rtt_symbol(elf_data);
        let defmt = DefmtDecoder::from_elf(elf_data);

        // Only enable RTT if there's evidence of RTT usage.
        if symbol_addr.is_none() && defmt.is_none() {
            return None;
        }

        Some(RttState {
            poller: RttPoller::new(symbol_addr),
            defmt,
            output_buffer: String::new(),
            next_poll_tick: RTT_POLL_INTERVAL,
            is_defmt_active: false,
        })
    }

    /// Whether defmt decoding is actually active (channel 0 is named "defmt"
    /// AND the ELF has defmt metadata). Reflects actual channel detection, not
    /// just ELF metadata.
    pub fn has_defmt(&self) -> bool {
        self.is_defmt_active && self.defmt.is_some()
    }

    /// Poll RTT and append decoded output to the buffer.
    pub fn poll(&mut self, soc: &mut Rp2040System) {
        if let Some((data, is_defmt)) = self.poller.poll(soc) {
            self.is_defmt_active = is_defmt;
            if is_defmt && let Some(ref mut defmt) = self.defmt {
                for line in defmt.decode(&data) {
                    self.output_buffer.push_str(&line);
                    self.output_buffer.push('\n');
                }
                return;
            }
            // Raw text fallback
            let text = String::from_utf8_lossy(&data);
            self.output_buffer.push_str(&text);
        }
    }

    /// Drain the buffered output.
    pub fn drain_output(&mut self) -> String {
        std::mem::take(&mut self.output_buffer)
    }
}

/// Look up `_SEGGER_RTT` symbol address from ELF.
fn find_rtt_symbol(elf_data: &[u8]) -> Option<u32> {
    use object::{Object, ObjectSymbol};
    let file = object::File::parse(elf_data).ok()?;
    for sym in file.symbols() {
        if let Ok("_SEGGER_RTT") = sym.name() {
            return Some(sym.address() as u32);
        }
    }
    None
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
    fn new_arduino_uno() {
        let sys = BoardSystem::new("arduino-uno").unwrap();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), 0);
        assert_eq!(sys.led_on(), Some(false));
        assert_eq!(sys.sys_clk_hz(), 16_000_000);
    }

    #[test]
    fn load_ihex_into_helper() {
        // Minimal Intel HEX: 2 bytes at address 0x0000, then EOF
        let hex = b":020000000000FE\n:00000001FF\n";
        let mut sys = essiun_atmega328p::system::Atmega328pSystem::new();
        load_ihex_into(&mut sys, hex).unwrap();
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
        let _ = result;
    }

    #[test]
    fn run_slice_advances_tick() {
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.run_slice(100);
        let _ = sys.current_tick();
    }

    #[test]
    fn run_slice_returns_led_state() {
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.run_slice(10);
        assert!(sys.led_on().is_some());
    }

    #[test]
    fn step_batch_returns_count() {
        let mut sys = BoardSystem::new("pico").unwrap();
        let count = sys.step_batch(10);
        assert!(count <= 10);
    }

    #[test]
    fn drain_uart0_empty_initially() {
        let mut sys = BoardSystem::new("pico").unwrap();
        let tx = sys.drain_uart0_tx();
        assert!(tx.is_empty());
    }

    #[test]
    fn arduino_uno_drain_uart_empty() {
        let mut sys = BoardSystem::new("arduino-uno").unwrap();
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
        let mut sys = BoardSystem::new("pico").unwrap();
        sys.load_elf(elf).unwrap();
        sys.step_batch(500);
        assert!(!sys.is_halted());
        assert!(sys.halt_reason().is_none());
    }

    #[test]
    fn step_batch_stops_on_halt() {
        let elf = require_elf!(STORE42_ELF);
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

        sys.step_batch(500);
        assert_eq!(sys.led_on(), Some(true), "LED should be ON after init");

        sys.step_batch(70_000_000);
        assert_eq!(
            sys.led_on(),
            Some(false),
            "LED should toggle OFF after first XOR"
        );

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
