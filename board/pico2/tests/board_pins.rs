//! The pins of the board that are not GPIOs: RUN, 3V3_EN, VSYS and VBUS.
//! The firmware is `soc/rp2350/tests/firmware/board_pins.s`.

use mimop::{
    assert_dsl::MemWidth,
    board::{Board, BoardDebug},
    board_io::{BoardInput, BoardSignals},
    record::{
        input::InputScript,
        replay::{ResolvedEvent, apply},
    },
    state::SaveState,
    time::Tick,
};
use mimop_pico2::Pico2;
use mimop_testkit::firmware::build_m33_asm;

const BOOTS: u64 = 0x2001_0000;
const CHIP_RESET: u64 = BOOTS + 4;
const VSYS: u64 = BOOTS + 8;
const VBUS: u64 = BOOTS + 12;
const POWER_ON: u64 = 1 << 16;
const RUN_PIN: u64 = 1 << 18;

fn firmware() -> Option<Vec<u8>> {
    let soc = concat!(env!("CARGO_MANIFEST_DIR"), "/../../soc/rp2350");
    build_m33_asm(soc, "board_pins")
}

fn start() -> Option<Pico2> {
    let mut board = Pico2::new();
    Board::load_elf(&mut board, &firmware()?).unwrap();
    settle(&mut board);
    Some(board)
}

fn settle(board: &mut Pico2) {
    let end = Tick(Board::current_tick(board).0 + 1_000_000);
    Board::run_until(board, end);
    assert!(!Board::is_halted(board), "{}", Board::debug_summary(board));
}

fn word(board: &Pico2, address: u64) -> u64 {
    board.read_memory(address, MemWidth::U32).unwrap()
}

/// The voltage in millivolts that the firmware measures.
fn adc(board: &mut Pico2) -> u64 {
    settle(board);
    (word(board, VSYS) * 3300 + 2048) / 4096
}

#[test]
fn run_holds_the_chip_in_reset() {
    let Some(mut board) = start() else { return };
    assert_eq!(word(&board, BOOTS), 1);
    assert_eq!(word(&board, CHIP_RESET), POWER_ON);
    assert!(board.led_on());
    board.set_button("run", true).unwrap();
    // A pulse on a pin that is low already.
    board.reset().unwrap();
    let time = Board::current_tick(&board).0;
    settle(&mut board);
    assert_eq!(Board::current_tick(&board).0, time + 1_000_000);
    assert!(!board.led_on());
    assert!(Board::halt_reason(&board).unwrap().contains("RUN"));
    assert_eq!(word(&board, BOOTS), 1);
    // The pin stays low in a saved state.
    let state = board.save_state().unwrap();
    let mut board = Pico2::new();
    board.restore_state(&state).unwrap();
    settle(&mut board);
    assert!(!board.led_on());
    assert_eq!(board.held_pins(), ["run"]);
    board.set_button("run", false).unwrap();
    assert!(board.held_pins().is_empty());
    settle(&mut board);
    assert!(board.led_on());
    assert_eq!(Board::halt_reason(&board), None);
    assert_eq!(word(&board, BOOTS), 2);
    assert_eq!(word(&board, CHIP_RESET) & (POWER_ON | RUN_PIN), RUN_PIN);
}

#[test]
fn the_regulator_switches_the_power_of_the_chip() {
    let Some(mut board) = start() else { return };
    board.set_button("3v3_en", true).unwrap();
    board.set_button("run", true).unwrap();
    assert_eq!(board.held_pins(), ["run", "3v3_en"]);
    settle(&mut board);
    assert!(!board.led_on());
    board.set_button("3v3_en", false).unwrap();
    settle(&mut board);
    assert_eq!(board.boot_drive(), None);
    board.set_button("run", false).unwrap();
    settle(&mut board);
    // SRAM and the program in it are lost, and flash is empty.
    assert_eq!(word(&board, BOOTS), 0);
    assert!(board.boot_drive().is_some());
}

#[test]
fn firmware_measures_a_third_of_vsys() {
    let Some(mut board) = start() else { return };
    let close = |mv: u64, expected: u64| assert!(mv.abs_diff(expected) <= 2, "{mv} {expected}");
    close(adc(&mut board), 4_700 / 3);
    let script = "version = 1\n[[event]]\ntick = 0\nadc = \"VSYS\"\nvolts = 3.0\n";
    let script = InputScript::from_toml(script).unwrap();
    assert_eq!(
        InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
        script
    );
    let event = ResolvedEvent {
        tick: 0,
        seq: 0,
        source: 0,
        index: 0,
        action: script.events[0].action.clone(),
    };
    apply(&mut board, &event, 0).unwrap();
    close(adc(&mut board), 1_000);
    board.set_button("run", true).unwrap();
    board.set_button("run", false).unwrap();
    close(adc(&mut board), 1_000);
}

#[test]
fn gpio24_shows_vbus() {
    let Some(mut board) = start() else { return };
    assert_eq!(word(&board, VBUS), 0);
    for plugged in [true, false] {
        board.usb().unwrap().set_cable(plugged);
        settle(&mut board);
        assert_eq!(word(&board, VBUS), u64::from(plugged));
        assert_eq!(board.external_gpio_drive().drive, 0);
    }
}

#[test]
fn firmware_loaded_while_the_chip_is_held_starts_afterwards() {
    let Some(elf) = firmware() else { return };
    for pin in ["run", "3v3_en"] {
        let mut board = Pico2::new();
        board.set_button(pin, true).unwrap();
        Board::load_elf(&mut board, &elf).unwrap();
        settle(&mut board);
        assert_eq!(board.held_pins(), [pin]);
        assert_eq!(word(&board, BOOTS), 0);
        board.set_button(pin, false).unwrap();
        settle(&mut board);
        assert_eq!(word(&board, BOOTS), 1);
        assert!(board.led_on());
    }
}
