use mimop_core::board::BoardSystem;
use mimop_core::state::{SaveState, state_payload_bytes};
use mimop_core::time::Tick;
use mimop_pico2::Pico2System;

const FIXTURE: &[u8] = include_bytes!("fixtures/state/exercised.state");

#[test]
fn fixture_payload_round_trips_and_continues() {
    assert_eq!(
        mimop_core::state::peek_state_header(FIXTURE)
            .unwrap()
            .schema_version,
        16
    );
    let mut board = Pico2System::new();
    board.restore_state(FIXTURE).unwrap();
    assert_eq!(
        state_payload_bytes(FIXTURE).unwrap(),
        state_payload_bytes(&board.save_state().unwrap()).unwrap()
    );
    let hash = mimop_core::state::firmware_fingerprint(&state_payload_bytes(FIXTURE).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "3904e0224635d4656fe9a3ce7a2aa6b61e870a83eba6d0786a4c2eea3f52cb93",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
    );
    let limit = Tick(BoardSystem::current_tick(&board).0 + 100);
    BoardSystem::run_until(&mut board, limit);
    assert!(!BoardSystem::is_halted(&board));
}

// Run with MIMOP_BLESS_STATE=1 cargo test -p mimop-pico2 --test state_format -- --ignored.
// A layout change requires bumping the SoC schema version and every embedding board schema, then re-blessing.
#[test]
#[ignore]
fn bless_fixture() {
    #[path = "../../../soc/rp2350/tests/hazard3/firmware.rs"]
    mod firmware;
    assert_eq!(std::env::var("MIMOP_BLESS_STATE").as_deref(), Ok("1"));
    let mut board = Pico2System::new();
    let rv = firmware::assemble(0x2000_0000, "li a0,41\naddi a0,a0,1")
        .expect("RISC-V clang required to bless fixture");
    board.load_elf(&rv).unwrap();
    assert!(board.step_one());
    std::fs::write(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/state/hazard3.state"
        ),
        board.save_state().unwrap(),
    )
    .unwrap();
    let mut board = Pico2System::new();
    let fw = mimop_testkit::firmware::build_m33_asm(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../soc/rp2350"),
        "dualcore_idle",
    )
    .expect("M33 toolchain required to bless fixture");
    BoardSystem::load_elf(&mut board, &fw).unwrap();
    BoardSystem::run_until(&mut board, Tick(100));
    assert!(!BoardSystem::is_halted(&board));
    let bytes = board.save_state().unwrap();
    std::fs::write(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/state/exercised.state"
        ),
        bytes,
    )
    .unwrap();
}

#[test]
#[ignore]
fn measure_two_million_ticks() {
    let mut board = Pico2System::new();
    let fw = mimop_testkit::firmware::build_m33_asm(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../soc/rp2350"),
        "dualcore_idle",
    )
    .unwrap();
    BoardSystem::load_elf(&mut board, &fw).unwrap();
    BoardSystem::run_until(&mut board, Tick(2_000_000));
    let start = std::time::Instant::now();
    let bytes = board.save_state().unwrap();
    let save = start.elapsed();
    let raw = state_payload_bytes(&bytes).unwrap().len();
    let mut restored = Pico2System::new();
    let start = std::time::Instant::now();
    restored.restore_state(&bytes).unwrap();
    let restore = start.elapsed();
    eprintln!(
        "rp-pico2: tick={}, raw={raw}, codec2={}, save={save:?}, restore={restore:?}",
        BoardSystem::current_tick(&board).0,
        bytes.len()
    );
}

#[test]
fn hazard3_fixture_continues() {
    let mut board = Pico2System::new();
    board
        .restore_state(include_bytes!("fixtures/state/hazard3.state"))
        .unwrap();
    assert_eq!(board.cpu_registers().arch_name(), "RISC-V Hazard3");
    assert!(board.step_one());
    assert_eq!(
        board.cpu_registers().get("a0"),
        Some(mimop_core::board::RegValue::U32(42))
    );
}

use mimop_core::board::BoardDebug as _;
