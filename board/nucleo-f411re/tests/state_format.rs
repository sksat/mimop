use essiun_core::board::BoardSystem;
use essiun_core::board_io::BoardInput;
use essiun_core::state::{SaveState, state_payload_bytes};
use essiun_core::time::Tick;
use essiun_nucleo_f411re::NucleoF411reSystem;

const FIXTURE: &[u8] = include_bytes!("fixtures/state/exercised.state");

#[test]
fn fixture_payload_round_trips_and_continues() {
    let mut board = NucleoF411reSystem::new();
    board.restore_state(FIXTURE).unwrap();
    assert!(board.snapshot().adc.next_event().is_some());
    assert!(board.snapshot().tim[1].output(0).is_some());
    assert!(
        state_payload_bytes(FIXTURE).unwrap()
            == state_payload_bytes(&board.save_state().unwrap()).unwrap(),
        "fixture payload changed"
    );
    let hash = essiun_core::state::firmware_fingerprint(&state_payload_bytes(FIXTURE).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "c0b3605137c7501dea3647ffc32d2ade1cf6b7ffbd6aa807eb076be3f75e2c7a",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump the SoC and board SCHEMA_VERSION; then update this hash."
    );
    let limit = Tick(BoardSystem::current_tick(&board).0 + 100);
    BoardSystem::run_until(&mut board, limit);
    assert!(!BoardSystem::is_halted(&board));
}

// Run with ESSIUN_BLESS_STATE=1 cargo test -p essiun_nucleo_f411re --test state_format -- --ignored.
#[test]
#[ignore]
fn bless_fixture() {
    assert_eq!(std::env::var("ESSIUN_BLESS_STATE").as_deref(), Ok("1"));
    let mut board = NucleoF411reSystem::new();
    let fw = essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "adc_demo")
        .expect("M4 toolchain required to bless fixture");
    BoardSystem::load_elf(&mut board, &fw).unwrap();
    board.set_adc_voltage(0, 0.825).unwrap();
    board.set_adc_voltage(1, 1.650).unwrap();
    board.set_adc_voltage(4, 3.3).unwrap();
    BoardSystem::run_until(&mut board, Tick(3_000));
    assert!(!BoardSystem::is_halted(&board));
    for (address, value) in [
        (0x4002_3840, (1 << 17) | 1),
        (0x4002_0020, 1 << 20),
        (0x4002_0000, 2 << 10),
        (0x4000_002c, 15),
        (0x4000_0034, 4),
        (0x4000_0028, 3),
        (0x4000_0018, 6 << 4),
        (0x4000_0020, 1),
        (0x4000_0000, 1),
        (0x4001_2008, 0),
        (0x4001_202c, 0),
        (0x4001_2034, 0),
        (0x4001_2004, 0),
        (0x4001_2008, 1),
        (0x4001_2008, 1 | (1 << 30)),
    ] {
        board.soc_mut().cpu_write32(address, value).unwrap();
    }
    BoardSystem::run_until(&mut board, Tick(3_005));
    assert!(board.snapshot().adc.next_event().is_some());
    assert!(board.snapshot().tim[1].output(0).is_some());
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
    let mut board = NucleoF411reSystem::new();
    let fw = essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), "hello").unwrap();
    BoardSystem::load_elf(&mut board, &fw).unwrap();
    BoardSystem::run_until(&mut board, Tick(2_000_000));
    let start = std::time::Instant::now();
    let bytes = board.save_state().unwrap();
    let save = start.elapsed();
    let raw = state_payload_bytes(&bytes).unwrap().len();
    let mut restored = NucleoF411reSystem::new();
    let start = std::time::Instant::now();
    restored.restore_state(&bytes).unwrap();
    let restore = start.elapsed();
    eprintln!(
        "nucleo-f411re: tick={}, raw={raw}, codec2={}, save={save:?}, restore={restore:?}",
        BoardSystem::current_tick(&board).0,
        bytes.len()
    );
}
