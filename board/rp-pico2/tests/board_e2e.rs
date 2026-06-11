//! Board-level E2E for Pico2System: real Cortex-M33 firmware driven
//! through the `BoardSystem` trait surface (load_elf / step_one /
//! led_states / drain_uart_tx) — the exact contract the CLI and the
//! web bridge consume. Firmware sources live in
//! `soc/rp2350/tests/firmware/` (shared with the SoC-level E2E).

use essiun_core::board::{BoardSystem, LedStates};
use essiun_rp_pico2::Pico2System;

fn build(name: &str) -> Option<Vec<u8>> {
    essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), name)
}

macro_rules! require_elf {
    ($name:expr) => {
        match build($name) {
            Some(elf) => elf,
            None => {
                eprintln!("skipping: arm-none-eabi toolchain not available");
                return;
            }
        }
    };
}

fn led_on(sys: &Pico2System) -> bool {
    matches!(sys.led_states(), LedStates::Single { on: true })
}

#[test]
fn blink_firmware_drives_led_through_board_api() {
    let elf = require_elf!("blink_sio");
    let mut sys = Pico2System::new();
    sys.load_elf(&elf).expect("ELF load via BoardSystem");

    // Setup (FUNCSEL + OE_SET + OUT_SET) is a handful of instructions.
    for _ in 0..50 {
        assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
    }
    assert!(led_on(&sys), "LED must be ON after firmware setup");

    // Observe a full OFF→ON toggle through the delay loop.
    let mut seen_off = false;
    let mut seen_on_again = false;
    for _ in 0..10_000 {
        assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
        if !led_on(&sys) {
            seen_off = true;
        } else if seen_off {
            seen_on_again = true;
            break;
        }
    }
    assert!(seen_off && seen_on_again, "LED must toggle OFF then ON");
}

#[test]
fn uart_firmware_outputs_through_board_api() {
    let elf = require_elf!("uart_hi");
    let mut sys = Pico2System::new();
    sys.load_elf(&elf).expect("ELF load via BoardSystem");
    for _ in 0..50 {
        assert!(sys.step_one(), "halted early: {:?}", sys.halt_reason());
    }
    assert_eq!(sys.drain_uart_tx(0), b"hi");
}

#[test]
fn load_elf_fully_resets_board_state() {
    let blink = require_elf!("blink_sio");
    let uart = require_elf!("uart_hi");
    let mut sys = Pico2System::new();

    sys.load_elf(&blink).unwrap();
    for _ in 0..200 {
        sys.step_one();
    }
    assert!(led_on(&sys));

    // Reload different firmware: tick, LED and UART buffers must reset.
    sys.load_elf(&uart).unwrap();
    assert_eq!(sys.current_tick().0, 0);
    assert!(!led_on(&sys), "LED state must reset on reload");
    assert!(sys.drain_uart_tx(0).is_empty());
}
