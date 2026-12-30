//! Phase S-3 PoC: firmware integration tests driven by TOML fixtures
//! and the Layer 2 assertion DSL.
//!
//! Each test loads a fixture from `tests/fixtures/firmware_signature/`,
//! builds the corresponding firmware ELF via `mimop_testkit::firmware::*`,
//! runs it on a freshly constructed `Rp2040System`, and evaluates the
//! fixture's assertion list against a `BoardAssertContext`. Compare
//! with the equivalent hand-rolled assertions in `tests/e2e.rs` — the
//! fixture form expresses the same expectations with no Rust-side
//! knowledge of the SoC's internal field names.

use std::path::PathBuf;

use mimop_core::board::BoardSystem;
use mimop_core::time::Tick;
use mimop_rp2040::system::Rp2040System;
use mimop_testkit::firmware_fixture::{
    BoardAssertContext, FixtureFile, evaluate_all, parse_assertions,
};

// ---------------------------------------------------------------------------
// BoardSystem shim
// ---------------------------------------------------------------------------

/// `BoardSystem` implementation for raw `Rp2040System` so test bodies
/// can reuse `testkit::firmware_fixture::BoardAssertContext` without
/// pulling in the `mimop-pico` board crate from a plain SoC test.
struct RawRp2040(Rp2040System);

impl mimop_core::board_io::BoardInput for RawRp2040 {}

impl mimop_core::board::BoardDebug for RawRp2040 {
    fn cpu_registers(&self) -> Box<dyn mimop_core::board::Registers> {
        self.0.cpu_registers()
    }
    fn read_memory(&self, addr: u64, width: mimop_core::assert_dsl::MemWidth) -> Option<u64> {
        self.0.read_memory_u64(addr, width)
    }
}
impl mimop_core::board_io::BoardSignals for RawRp2040 {
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.0.periph.uart0.drain_tx(),
            1 => self.0.periph.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }
    fn led_states(&self) -> mimop_core::board::LedStates {
        mimop_core::board::LedStates::None
    }
    fn gpio_output_state(&self) -> mimop_core::board::GpioSnapshot {
        mimop_core::board::GpioSnapshot {
            output: u64::from(self.0.resolved_gpio.out()),
            output_enable: u64::from(self.0.resolved_gpio.oe()),
            pin_count: 30,
        }
    }
}
impl BoardSystem for RawRp2040 {
    fn load_elf(&mut self, data: &[u8]) -> Result<mimop_core::board::LoadResult, String> {
        let r = self.0.load_elf(data).map_err(|e| e.to_string())?;
        Ok(mimop_core::board::LoadResult {
            segments_loaded: r.segments_loaded,
            bytes_loaded: r.bytes_loaded,
            entry_point: r.entry_point,
        })
    }
    fn step_one(&mut self) -> bool {
        self.0.step_one().is_some()
    }
    fn run_until(&mut self, limit: Tick) {
        self.0.run_until(limit);
    }
    fn is_halted(&self) -> bool {
        self.0.is_halted()
    }
    fn halt_reason(&self) -> Option<&str> {
        self.0.halt_reason()
    }
    fn current_tick(&self) -> Tick {
        self.0.current_tick
    }
    fn sys_clk_hz(&self) -> u64 {
        125_000_000
    }

    fn debug_summary(&self) -> String {
        String::new()
    }
}

// ---------------------------------------------------------------------------
// Fixture loading helpers
// ---------------------------------------------------------------------------

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("firmware_signature")
        .join(format!("{name}.toml"))
}

fn build_firmware(name: &str) -> Option<Vec<u8>> {
    mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), name)
}

/// Drive a single fixture through the Phase S-3 runner:
/// 1. Parse the TOML file.
/// 2. Build the firmware ELF (skip the test if the toolchain is missing).
/// 3. Load + run on a fresh `Rp2040System`, honoring the fixture's
///    `run_until_tick` / `run_steps` limit.
/// 4. Evaluate every assertion and panic on the first failure.
fn run_fixture(name: &str) {
    let fixture =
        FixtureFile::from_path(fixture_path(name)).unwrap_or_else(|e| panic!("{name}.toml: {e}"));
    let assertions = parse_assertions(&fixture).unwrap_or_else(|e| panic!("{name}.toml: {e}"));

    let elf_data = match build_firmware(&fixture.firmware) {
        Some(d) => d,
        None => {
            mimop_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{name}: arm-none-eabi toolchain not available"
            ));
            return;
        }
    };

    let mut board = RawRp2040(Rp2040System::new());
    BoardSystem::load_elf(&mut board, &elf_data)
        .unwrap_or_else(|e| panic!("{name}: load_elf failed: {e}"));

    mimop_testkit::firmware_fixture::run_board_per_fixture(&mut board, &fixture)
        .unwrap_or_else(|e| panic!("{name}: {e}"));

    let ctx = BoardAssertContext::new(&board);
    let failures = evaluate_all(&assertions, &ctx);
    if !failures.is_empty() {
        let mut msg = format!("{} assertion(s) failed in {name}.toml:\n", failures.len());
        for (a, reason) in &failures {
            let label = a
                .name
                .as_deref()
                .map(|n| format!("'{}'", n))
                .unwrap_or_else(|| format!("'{}'", a.source));
            msg.push_str(&format!("  [{label}] {reason} (expr: {})\n", a.source));
        }
        panic!("{msg}");
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn fixture_store42() {
    run_fixture("store42");
}

#[test]
fn fixture_blink_simple() {
    run_fixture("blink_simple");
}

#[test]
fn fixture_timer_irq() {
    run_fixture("timer_irq");
}
