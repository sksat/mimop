use mimop::board::Board;
use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_nucleo_g071rb::NucleoG071rb;
use mimop_stm32g071::gpio::PortId;
use mimop_testkit::firmware::build_g071_freertos;
use mimop_testkit::firmware_pins::{KnownBuild, check};
use std::sync::OnceLock;

static ELF: OnceLock<Option<Vec<u8>>> = OnceLock::new();
fn firmware() -> Option<&'static Vec<u8>> {
    ELF.get_or_init(|| build_g071_freertos(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

#[test]
fn freertos_queue_timer_and_chunking() {
    let Some(elf) = firmware() else { return };
    let mut baseline = NucleoG071rb::new();
    baseline.load_elf(elf).unwrap();
    baseline.run_until(Tick(200_000));
    assert!(!baseline.is_halted(), "{:?}", baseline.halt_reason());
    let frames = baseline.take_tx_on_pin(PortId::A, 2);
    let output: Vec<u8> = frames.iter().map(|f| f.data as u8).collect();
    assert_eq!(
        output,
        include_bytes!("firmware-freertos/expected/freertos_demo.txt")
    );
    let snapshot = baseline.snapshot();
    let mut chunked = NucleoG071rb::new();
    chunked.load_elf(elf).unwrap();
    for end in (1..=200_000).step_by(7_919) {
        chunked.run_until(Tick(end));
    }
    chunked.run_until(Tick(200_000));
    assert!(!chunked.is_halted(), "{:?}", chunked.halt_reason());
    assert_eq!(chunked.drain_uart_tx(0), output);
    assert_eq!(chunked.snapshot(), snapshot);
    const KNOWN: &[KnownBuild<'_>] = &[
        KnownBuild {
            fingerprint: "813e66bb50ac3ecb",
            toolchain: "arm-none-eabi-gcc 16.2.0 (Arch Linux)",
            values: &[("sleep_ff_ticks", 158_935), ("last_frame", 98_587)],
        },
        KnownBuild {
            fingerprint: "6483c74c2311aa0f",
            toolchain: "arm-none-eabi-gcc 14.2.1 (ubuntu-26.04 15:14.2.rel1-1)",
            values: &[("sleep_ff_ticks", 158_971), ("last_frame", 98_560)],
        },
    ];
    check(
        "g071 freertos",
        elf,
        KNOWN,
        &[
            ("sleep_ff_ticks", baseline.soc().sleep_ff_ticks()),
            ("last_frame", frames.last().unwrap().end.0),
        ],
    );
}

#[test]
fn freertos_restore_at_timer_boundary() {
    let Some(elf) = firmware() else { return };
    let mut original = NucleoG071rb::new();
    original.load_elf(elf).unwrap();
    original.run_until(Tick(50_000));
    assert!(!original.is_halted(), "{:?}", original.halt_reason());
    let bytes = original.save_state().unwrap();
    let mut restored = NucleoG071rb::new();
    restored.restore_state(&bytes).unwrap();
    original.run_until(Tick(200_000));
    restored.run_until(Tick(200_000));
    assert!(!restored.is_halted(), "{:?}", restored.halt_reason());
    assert_eq!(original.snapshot(), restored.snapshot());
    assert_eq!(original.drain_uart_tx(0), restored.drain_uart_tx(0));
}

#[test]
fn freertos_step_prefix_matches_batch() {
    let Some(elf) = firmware() else { return };
    let mut stepped = NucleoG071rb::new();
    stepped.load_elf(elf).unwrap();
    for _ in 0..10_000 {
        assert!(stepped.step_one(), "{:?}", stepped.halt_reason());
    }
    let prefix_tick = stepped.current_tick();
    let mut batch = NucleoG071rb::new();
    batch.load_elf(elf).unwrap();
    batch.run_until(prefix_tick);
    assert_eq!(stepped.snapshot(), batch.snapshot());
    stepped.run_until(Tick(200_000));
    batch.run_until(Tick(200_000));
    assert_eq!(stepped.snapshot(), batch.snapshot());
}

use mimop::board::BoardSignals as _;
