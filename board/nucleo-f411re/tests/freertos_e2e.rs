use mimop::board::{Board as BoardTrait, BoardInput};
use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_nucleo_f411re::NucleoF411re as Board;
use mimop_stm32f4 as soc;
use mimop_testkit::firmware::build_f411_freertos as build_freertos;
use mimop_testkit::firmware_pins::{KnownBuild, check};
use soc::{gpio::PortId, snapshot::Stm32f411Snapshot as Snapshot};
use std::sync::OnceLock;

const TEST_NAME: &str = "f411 freertos_e2e";
const KNOWN: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "b125dd9e793aeaff",
        toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
        values: &[
            ("done", 690_861),
            ("first_systick_entry", 51_231),
            ("first_rx_entry", 100_001),
            ("fp_iters_0", 24),
            ("fp_iters_1", 41),
            ("idle_at_done", 31),
        ],
    },
    KnownBuild {
        fingerprint: "52d04464e5861711",
        toolchain: "arm-none-eabi-gcc 13.2.1 (ubuntu-24.04 15:13.2.rel1-2, CI)",
        values: &[
            ("done", 690_980),
            ("first_systick_entry", 51_314),
            ("first_rx_entry", 100_001),
            ("fp_iters_0", 24),
            ("fp_iters_1", 41),
            ("idle_at_done", 31),
        ],
    },
    KnownBuild {
        fingerprint: "7f328e39b38b1aa5",
        toolchain: "arm-none-eabi-gcc 14.2.1 (ubuntu-26.04 15:14.2.rel1-1)",
        values: &[
            ("done", 690_896),
            ("first_systick_entry", 51_259),
            ("first_rx_entry", 100_001),
            ("fp_iters_0", 24),
            ("fp_iters_1", 41),
            ("idle_at_done", 31),
        ],
    },
];

include!("common/freertos.rs");
