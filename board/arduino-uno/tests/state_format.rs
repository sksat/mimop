use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_core::board::BoardSystem;
use essiun_core::state::{SaveState, state_payload_bytes};
use essiun_core::time::Tick;

const FIXTURE: &[u8] = include_bytes!("fixtures/state/exercised.state");

#[test]
fn fixture_payload_round_trips_and_continues() {
    let mut board = ArduinoUnoSystem::new();
    board.restore_state(FIXTURE).unwrap();
    assert_eq!(
        state_payload_bytes(FIXTURE).unwrap(),
        state_payload_bytes(&board.save_state().unwrap()).unwrap()
    );
    let hash = essiun_core::state::firmware_fingerprint(&state_payload_bytes(FIXTURE).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "a07de07b6e5414542d999f1dab5d1b02365dcb70627fb145d4ff8b8a2c0db75d",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
    );
    let limit = Tick(BoardSystem::current_tick(&board).0 + 100);
    BoardSystem::run_until(&mut board, limit);
    assert!(!BoardSystem::is_halted(&board));
}

// Run with ESSIUN_BLESS_STATE=1 cargo test -p essiun_arduino_uno --test state_format -- --ignored.
// A layout change requires bumping the SoC schema version and every embedding board schema, then re-blessing.
#[test]
#[ignore]
fn bless_fixture() {
    assert_eq!(std::env::var("ESSIUN_BLESS_STATE").as_deref(), Ok("1"));
    let mut board = ArduinoUnoSystem::new();
    board.soc_mut().load_flash(0, &0xcfffu16.to_le_bytes());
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
    let mut board = ArduinoUnoSystem::new();
    board.soc_mut().load_flash(0, &0xcfffu16.to_le_bytes());
    BoardSystem::run_until(&mut board, Tick(2_000_000));
    let start = std::time::Instant::now();
    let bytes = board.save_state().unwrap();
    let save = start.elapsed();
    let raw = state_payload_bytes(&bytes).unwrap().len();
    let mut restored = ArduinoUnoSystem::new();
    let start = std::time::Instant::now();
    restored.restore_state(&bytes).unwrap();
    let restore = start.elapsed();
    eprintln!(
        "arduino-uno: tick={}, raw={raw}, codec2={}, save={save:?}, restore={restore:?}",
        BoardSystem::current_tick(&board).0,
        bytes.len()
    );
}
