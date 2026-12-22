use essiun_core::board::BoardSystem;
use essiun_core::state::{SaveState, state_payload_bytes};
use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;

const FIXTURE: &[u8] = include_bytes!("fixtures/state/exercised.state");

#[test]
fn fixture_payload_round_trips_and_continues() {
    let mut board = PicoSystem::new();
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
        hash, "e4dd18b2a10214095115f72ece89259f5826c5cb476f1a084bdcc72a010a828b",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
    );
    let limit = Tick(BoardSystem::current_tick(&board).0 + 100);
    BoardSystem::run_until(&mut board, limit);
    assert!(!BoardSystem::is_halted(&board));
}

// Run with ESSIUN_BLESS_STATE=1 cargo test -p essiun_rp_pico --test state_format -- --ignored.
// A layout change requires bumping the SoC schema version and every embedding board schema, then re-blessing.
#[test]
#[ignore]
fn bless_fixture() {
    assert_eq!(std::env::var("ESSIUN_BLESS_STATE").as_deref(), Ok("1"));
    let mut board = PicoSystem::new();
    let pc = 0x2000_0100;
    board.soc_mut().bus.sram_mut().load(pc, &[0xfe, 0xe7]);
    board.soc_mut().core0.cpu.pc = pc;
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
    let mut board = PicoSystem::new();
    let pc = 0x2000_0100;
    board.soc_mut().bus.sram_mut().load(pc, &[0xfe, 0xe7]);
    board.soc_mut().core0.cpu.pc = pc;
    BoardSystem::run_until(&mut board, Tick(2_000_000));
    let start = std::time::Instant::now();
    let bytes = board.save_state().unwrap();
    let save = start.elapsed();
    let raw = state_payload_bytes(&bytes).unwrap().len();
    let mut restored = PicoSystem::new();
    let start = std::time::Instant::now();
    restored.restore_state(&bytes).unwrap();
    let restore = start.elapsed();
    eprintln!(
        "rp-pico: tick={}, raw={raw}, codec2={}, save={save:?}, restore={restore:?}",
        BoardSystem::current_tick(&board).0,
        bytes.len()
    );
}
