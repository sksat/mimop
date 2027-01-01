use std::sync::OnceLock;
use std::time::Instant;

use mimop::board::Board as BoardTrait;
use mimop::time::Tick;
use mimop_nucleo_f446re::NucleoF446re as Board;
use mimop_stm32f4 as soc;
use mimop_stm32f4::gpio::PortId;
use mimop_testkit::firmware::{F446Elfs, build_f446_hal};
use mimop_testkit::firmware_pins::{KnownBuild, check as check_pin};
use soc::f446::Stm32f446Snapshot as Snapshot;

// The HAL splits 48 million ticks across three 24-bit SysTick reloads.
// Allow 24 ticks per reload for polling and setup (66 ticks total on rustc 1.90).
const SYST_OVERHEAD: u64 = 3 * 24;
const PIN_HAL_BLINKY_TIMER_IRQ: &[KnownBuild<'_>] = &[KnownBuild {
    fingerprint: "e5b3d2f3f9144f9a",
    toolchain: "rustc 1.90.0 (Arch Linux local CARGO_HOME)",
    values: &[
        ("edge_0", 705),
        ("edge_1", 16_000_857),
        ("edge_2", 32_000_817),
        ("edge_3", 48_000_817),
    ],
}];
const PIN_HAL_DELAY_SYST_BLINKY: &[KnownBuild<'_>] = &[KnownBuild {
    fingerprint: "2c94186d02429f58",
    toolchain: "rustc 1.90.0 (Arch Linux local CARGO_HOME)",
    values: &[("edge_0", 874), ("edge_1", 48_000_940)],
}];

static FIRMWARE: OnceLock<Option<F446Elfs>> = OnceLock::new();

fn firmware() -> Option<&'static F446Elfs> {
    FIRMWARE
        .get_or_init(|| build_f446_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

include!("../../nucleo-f411re/tests/common/hal.rs");

// RM0390 USART3 and DS10693 AF7. The VCP remains on USART2.
#[test]
fn hal_usart3_tx() {
    let Some(fw) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&fw.usart3).unwrap();
    b.run_until(Tick(100_000));
    let frames = b.soc_mut().bus_mut().take_tx_on_pin(PortId::B, 10);
    assert_eq!(frames.iter().map(|f| f.data).collect::<Vec<_>>(), [0x55]);
}

// RM0390 §14. DAC channel outputs on PA4 and PA5 after the APB transfer.
#[test]
fn hal_dac_drives_both_pads() {
    use mimop::board_io::BoardSignals;
    let Some(fw) = firmware() else { return };
    let mut b = Board::new();
    b.load_elf(&fw.dac).unwrap();
    b.run_until(Tick(100_000));
    assert_eq!(b.analog_output_millivolts(4), Some(1100));
    assert_eq!(b.analog_output_millivolts(5), Some(2200));
}
