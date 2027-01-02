use mimop::{
    board::{Board, LedStates},
    board_io::{BoardInput, BoardSignals},
    state::{SaveState, peek_state_header},
    time::Tick,
};
use mimop_arduino_nano::ArduinoNano;

fn line(board: &mut ArduinoNano) -> String {
    let mut text = Vec::new();
    for _ in 0..100 {
        let limit = Tick(board.current_tick().0 + 10_000);
        board.run_until(limit);
        text.extend(board.drain_uart_tx(0));
    }
    let text = String::from_utf8(text).unwrap();
    text.lines().rev().nth(1).unwrap().to_owned()
}

#[test]
fn arduino_sketch_reads_the_analog_only_pins() {
    let Some(hex) = mimop_testkit::firmware::build_pio_hex(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../soc/atmega328p"),
        "nano_analog",
    ) else {
        return;
    };
    let mut board = ArduinoNano::new();
    board.load_firmware(&hex).unwrap();
    // AVcc is the reference: 1024 * 1.25 / 5 and 1024 * 3.75 / 5.
    board.set_adc_voltage(6, 1.25).unwrap();
    board.set_adc_voltage(7, 3.75).unwrap();
    assert_eq!(line(&mut board), "256 768");
    let lit = (0..2_000).any(|_| {
        let limit = Tick(board.current_tick().0 + 100);
        board.run_until(limit);
        board.led_states() == LedStates::Single { on: true }
    });
    assert!(lit, "the sketch toggles L");

    let mut copy = ArduinoNano::new();
    copy.restore_state(&board.save_state().unwrap()).unwrap();
    assert_eq!(copy.host_adc_millivolts(7), Some(3750));
    copy.set_adc_voltage(7, 0.).unwrap();
    assert_eq!(line(&mut copy), "256 0");
}

#[test]
fn board_pins_follow_the_nano_pinout() {
    let mut board = ArduinoNano::new();
    assert_eq!(board.input_capabilities().adc_channels, 0x3ff);
    for (name, pad) in [("D13", 5), ("SDA", 12), ("A6", 23), ("ADC7", 24)] {
        assert_eq!(board.pin_by_name(name), Some(pad), "{name}");
    }
    // A6 and A7 have no port, so nothing can drive them as digital pins.
    assert!(!board.input_capabilities().can_drive(23));
    assert!(board.drive_gpio(23, Some(true)).is_err());
    assert_eq!(board.pin_functions(24).len(), 1);
}

#[test]
fn state_names_the_board_and_its_package() {
    let state = ArduinoNano::new().save_state().unwrap();
    assert_eq!(peek_state_header(&state).unwrap().id, "arduino-nano");
    assert_eq!(ArduinoNano::new().soc().variant().package, "VQFN32");
}
