//! Board-level E2E for `XiaoRp2350System`: real Cortex-M33 firmware driven
//! through the `BoardSystem` trait surface (load_elf / step_one / run_until /
//! led_states / read_memory / drain_uart_tx) — the exact contract the CLI and
//! the web bridge consume.
//!
//! Guards against the board regressing to a stub that never executes an
//! instruction. Firmware sources are shared with the SoC-level E2E in
//! `soc/rp2350/tests/firmware/`.

use mimop_core::assert_dsl::MemWidth;
use mimop_core::board::{BoardSystem, LedStates};
use mimop_core::time::Tick;
use mimop_xiao_rp2350::XiaoRp2350System;

fn build(name: &str) -> Option<Vec<u8>> {
    mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), name)
}

macro_rules! require_elf {
    ($name:expr) => {
        match build($name) {
            Some(elf) => elf,
            None => {
                mimop_testkit::toolchain::require_toolchain_or_skip(
                    "arm-none-eabi toolchain not available",
                );
                return;
            }
        }
    };
}

/// XIAO user LED (yellow, GP25) is **active-low**: `LedStates::Single { on }`
/// is true only while the pin is driven LOW.
fn user_led_on(sys: &XiaoRp2350System) -> bool {
    matches!(sys.led_states(), LedStates::Single { on: true })
}

#[test]
fn load_elf_delegates_to_rp2350_system() {
    let elf = require_elf!("blink_sio");
    let mut sys = XiaoRp2350System::new();
    let result = sys.load_elf(&elf).expect("ELF load via BoardSystem");
    assert!(result.segments_loaded >= 1);
    assert!(result.bytes_loaded > 0);
    // minimal.ld places everything at SRAM base; the reset vector lives in
    // the second word, so the entry point must land inside SRAM.
    assert!(
        (0x2000_0000..0x2008_2000).contains(&result.entry_point),
        "entry point {:#010x} outside RP2350 SRAM",
        result.entry_point
    );
}

#[test]
fn step_one_advances_cpu() {
    let elf = require_elf!("blink_sio");
    let mut sys = XiaoRp2350System::new();
    sys.load_elf(&elf).unwrap();
    assert_eq!(sys.current_tick(), Tick::ZERO);

    let before = sys.current_tick().0;
    assert!(sys.step_one(), "step_one must make progress after load_elf");
    assert!(
        sys.current_tick().0 > before,
        "tick must advance: {before} -> {}",
        sys.current_tick().0
    );
}

#[test]
fn run_until_advances_to_limit() {
    let elf = require_elf!("blink_sio");
    let mut sys = XiaoRp2350System::new();
    sys.load_elf(&elf).unwrap();

    sys.run_until(Tick(500));
    assert!(!sys.is_halted(), "halted: {:?}", sys.halt_reason());
    assert!(
        sys.current_tick().0 >= 500,
        "run_until must reach the limit, got {}",
        sys.current_tick().0
    );
}

#[test]
fn blink_firmware_drives_user_led_active_low() {
    // `blink_sio` drives GPIO25 HIGH after setup and then toggles it. On the
    // Pico 2 that means "LED on"; on the XIAO the user LED is active-low, so
    // the same firmware must report the *inverse* state here.
    let elf = require_elf!("blink_sio");
    let mut sys = XiaoRp2350System::new();
    sys.load_elf(&elf).unwrap();

    for _ in 0..50 {
        assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
    }
    assert!(
        !user_led_on(&sys),
        "GPIO25 driven HIGH ⇒ active-low user LED is OFF"
    );

    // The XOR toggle pulls GPIO25 LOW, which lights the active-low LED.
    let mut seen_on = false;
    for _ in 0..10_000 {
        assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
        if user_led_on(&sys) {
            seen_on = true;
            break;
        }
    }
    assert!(seen_on, "user LED must light up when GPIO25 goes LOW");
}

#[test]
fn read_memory_reads_loaded_firmware_image() {
    let elf = require_elf!("blink_sio");
    let mut sys = XiaoRp2350System::new();
    sys.load_elf(&elf).unwrap();

    // First word of the vector table is the initial SP (0x2008_0000).
    assert_eq!(
        sys.read_memory(0x2000_0000, MemWidth::U32),
        Some(0x2008_0000)
    );
    // Unmapped address must stay `None`, not silently read as zero.
    assert_eq!(sys.read_memory(0x0100_0000, MemWidth::U32), None);
}

#[test]
fn uart_firmware_outputs_through_board_api() {
    let elf = require_elf!("uart_hi");
    let mut sys = XiaoRp2350System::new();
    sys.load_elf(&elf).unwrap();
    for _ in 0..50 {
        assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
    }
    assert_eq!(sys.drain_uart_tx(0), b"hi");
}

#[test]
fn load_elf_fully_resets_board_state() {
    use mimop_core::board_io::BoardInput;
    let blink = require_elf!("blink_sio");
    let uart = require_elf!("uart_hi");
    let mut sys = XiaoRp2350System::new();

    sys.usb().unwrap().set_cable(true);
    sys.load_elf(&blink).unwrap();
    for _ in 0..200 {
        sys.step_one();
    }
    assert!(sys.current_tick().0 > 0);

    sys.load_elf(&uart).unwrap();
    assert!(sys.usb().unwrap().cable_plugged());
    assert_eq!(sys.current_tick(), Tick::ZERO, "tick must reset on reload");
    assert!(sys.drain_uart_tx(0).is_empty());
    assert_eq!(
        sys.gpio_output_state().output_enable,
        0,
        "GPIO state must reset on reload"
    );
}

use mimop_core::board::BoardDebug as _;

use mimop_core::board::BoardSignals as _;
