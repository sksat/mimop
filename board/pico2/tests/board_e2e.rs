//! Board-level E2E for Pico2System: real Cortex-M33 firmware driven
//! through the `BoardSystem` trait surface (load_elf / step_one /
//! led_states / drain_uart_tx) — the exact contract the CLI and the
//! web bridge consume. Firmware sources live in
//! `soc/rp2350/tests/firmware/` (shared with the SoC-level E2E).

use mimop_core::board::{BoardSystem, LedStates};
use mimop_pico2::Pico2System;

fn build(name: &str) -> Option<Vec<u8>> {
    if name == "gpioc_ops" {
        mimop_testkit::firmware::build_pico_sdk_rp2350_firmware(env!("CARGO_MANIFEST_DIR"), name)
    } else {
        mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), name)
    }
}

macro_rules! require_elf {
    ($name:expr) => {
        match build($name) {
            Some(elf) => elf,
            None => {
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
    use mimop_core::board_io::BoardInput;
    let blink = require_elf!("blink_sio");
    let uart = require_elf!("uart_hi");
    let mut sys = Pico2System::new();

    sys.usb().unwrap().set_cable(true);
    sys.load_elf(&blink).unwrap();
    for _ in 0..200 {
        sys.step_one();
    }
    assert!(led_on(&sys));

    // Reload different firmware: tick, LED and UART buffers must reset.
    sys.load_elf(&uart).unwrap();
    assert!(sys.usb().unwrap().cable_plugged());
    assert_eq!(sys.current_tick().0, 0);
    assert!(!led_on(&sys), "LED state must reset on reload");
    assert!(sys.drain_uart_tx(0).is_empty());
}

#[test]
fn elf_machine_selects_both_cores_on_reload() {
    #[path = "../../../soc/rp2350/tests/hazard3/firmware.rs"]
    mod firmware;
    use mimop_pico2::rp2350::system::{Arch, ArchSel};
    let Some(elf) = firmware::assemble(0x2000_0000, "li a0,42") else {
        return;
    };
    let mut board = Pico2System::new();
    board.load_elf(&elf).unwrap();
    assert_eq!(
        board.soc().arch_sel(),
        ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV
        }
    );
    assert!(board.step_one());
    assert_eq!(board.cpu_registers().get("a0").unwrap().as_u64(), 42);
    board.load_elf(&require_elf!("blink_sio")).unwrap();
    assert_eq!(board.soc().arch_sel(), ArchSel::default());
    assert!(board.step_one());
}

/// Run a `gpioc_ops`-style firmware to its `done` loop (r0 = 0x600D600D)
/// through the board API and return the `gpio_output_state` snapshot.
fn run_gpioc_firmware(name: &str) -> Option<(mimop_core::board::GpioSnapshot, bool)> {
    let elf = build(name)?;
    let mut sys = Pico2System::new();
    sys.load_elf(&elf).expect("ELF load via BoardSystem");
    let done = |sys: &Pico2System| match &sys.soc().core0 {
        mimop_pico2::rp2350::system::CpuCore::Arm(state) => state.reg.r[0] == 0x600D_600D,
        _ => unreachable!("core0 is ARM"),
    };
    for _ in 0..400 {
        if done(&sys) {
            break;
        }
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    }
    assert!(done(&sys), "{name} did not reach its done loop");
    Some((sys.gpio_output_state(), led_on(&sys)))
}

#[test]
fn gpioc_firmware_output_matches_sio_twin_through_board_api() {
    // The GPIO coprocessor (CP0) drives the same
    // pins as the equivalent SIO MMIO firmware, observed through the
    // BoardSystem snapshot the CLI / web bridge consume.
    let (Some((via_gpioc, led_gpioc)), Some((via_sio, led_sio))) = (
        run_gpioc_firmware("gpioc_ops"),
        run_gpioc_firmware("gpioc_ops_sio"),
    ) else {
        return;
    };
    assert_eq!(via_gpioc.output, via_sio.output);
    assert_eq!(via_gpioc.output_enable, via_sio.output_enable);
    // FUNCSEL = SIO on GPIO0-7, 25 and 32-35 (see gpioc_ops_startup.s).
    assert_eq!(via_gpioc.output, 0x0200_0084 | 0xB << 32);
    assert_eq!(via_gpioc.output_enable, 0x0200_00B7 | 0xF << 32);
    assert_eq!(via_gpioc.pin_count, 48);
    assert!(led_gpioc && led_sio, "GPIO25 (LED) driven high by both");
}

use mimop_core::board::BoardDebug as _;

use mimop_core::board::BoardSignals as _;
