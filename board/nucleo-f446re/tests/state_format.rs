use mimop_core::{
    board::Board as BoardTrait,
    board_io::BoardInput,
    state::{SaveState, firmware_fingerprint, state_payload_bytes},
    time::Tick,
};
use mimop_nucleo_f446re::NucleoF446re as Board;
use mimop_nucleo_f446re::NucleoF446reWiring;
use mimop_stm32f4::Wiring;

fn check(board: &Board, expected: &str) {
    assert_eq!(NucleoF446reWiring::SCHEMA_VERSION, 10);
    let bytes = board.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, expected,
        "review board schema before changing the payload hash"
    );
}

#[test]
fn default_payload_hash() {
    check(
        &Board::new(),
        "bd1b3ed0162e243966ebb662246a3409afa25819aadaadc59aad96d5819c617c",
    );
}

#[test]
fn exercised_payload_round_trips_and_continues() {
    let mut board = Board::new();
    let soc = board.soc_mut();
    soc.bus_mut().load_flash(0, &0x2002_0000u32.to_le_bytes());
    soc.bus_mut().load_flash(4, &0x0800_0041u32.to_le_bytes());
    soc.bus_mut().load_flash(0x40, &0xe7feu16.to_le_bytes());
    soc.reset().unwrap();
    board.set_button("B1", true).unwrap();
    board.set_adc_voltage(0, 0.825).unwrap();
    board.drive_gpio(7, Some(true)).unwrap();
    // Keep ADC conversion and TIM2 PWM in flight across the checkpoint.
    for (address, value) in [
        (0x4002_3830, 1),
        (0x4002_3840, 1),
        (0x4002_3844, 1 << 8),
        (0x4002_0020, 1 << 20),
        (0x4002_0000, 2 << 10),
        (0x4000_002c, 15),
        (0x4000_0034, 4),
        (0x4000_0028, 3),
        (0x4000_0018, 6 << 4),
        (0x4000_0020, 1),
        (0x4000_0000, 1),
        (0x4001_2008, 1),
        (0x4001_2008, 1 | (1 << 30)),
        (0x4002_3894, 1 << 29),
        (0xe000_e460, 0xa0),
        (0xe000_e10c, 1),
    ] {
        board.soc_mut().cpu_write32(address, value).unwrap();
    }
    board.run_until(Tick(5));
    assert!(board.snapshot().adc.next_event().is_some());
    assert!(board.snapshot().tim[1].output(0).is_some());
    check(
        &board,
        "06d980f81371fc64318aec016bbb279c9b4599d998ced6c81b63cb40c20e1c6e",
    );
    let bytes = board.save_state().unwrap();
    let mut restored = Board::new();
    restored.restore_state(&bytes).unwrap();
    assert!(restored.save_state().unwrap() == bytes);
    for b in [&mut board, &mut restored] {
        b.run_until(Tick(105));
        assert!(!b.is_halted());
    }
    assert!(board.save_state().unwrap() == restored.save_state().unwrap());
}
