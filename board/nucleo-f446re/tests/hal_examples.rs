use std::sync::OnceLock;
use std::time::Instant;

use essiun_core::board::BoardSystem;
use essiun_core::time::Tick;
use essiun_nucleo_f446re::NucleoF446reSystem as Board;
use essiun_stm32f446 as soc;
use essiun_stm32f446::gpio::PortId;
use essiun_testkit::firmware::{F446Elfs, build_f446_hal};
use essiun_testkit::firmware_pins::{KnownBuild, check as check_pin};
use soc::snapshot::Stm32f446Snapshot as Snapshot;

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
