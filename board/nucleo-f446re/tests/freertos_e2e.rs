use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::state::SaveState;
use essiun_core::time::Tick;
use essiun_nucleo_f446re::NucleoF446reSystem as Board;
use essiun_stm32f446 as soc;
use essiun_testkit::firmware::build_f446_freertos as build_freertos;
use essiun_testkit::firmware_pins::{KnownBuild, check};
use soc::{gpio::PortId, snapshot::Stm32f446Snapshot as Snapshot};
use std::sync::OnceLock;

const TEST_NAME: &str = "f446 freertos_e2e";
// Unlike F411, IRQs 72 and 84 need separate priority stores, adding three
// instruction ticks before DONE with GCC 16.2. The event order is identical.
const KNOWN: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "b45a262755252640",
        toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
        values: &[
            ("done", 690_864),
            ("first_systick_entry", 51_231),
            ("first_rx_entry", 100_001),
            ("fp_iters_0", 24),
            ("fp_iters_1", 41),
            ("idle_at_done", 31),
        ],
    },
    KnownBuild {
        fingerprint: "ab5ece57be4dfb17",
        toolchain: "arm-none-eabi-gcc 13.2.1 (ubuntu-24.04 15:13.2.rel1-2, CI image)",
        values: &[
            ("done", 690_983),
            ("first_systick_entry", 51_314),
            ("first_rx_entry", 100_001),
            ("fp_iters_0", 24),
            ("fp_iters_1", 41),
            ("idle_at_done", 31),
        ],
    },
];

include!("../../nucleo-f411re/tests/common/freertos.rs");
