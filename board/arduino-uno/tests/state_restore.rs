use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_core::{
    board::{BoardControl, BoardSystem},
    board_io::{BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};

#[test]
fn board_inputs_and_continuation() {
    let mut board = ArduinoUnoSystem::new();
    board.soc_mut().load_flash(0, &0xcfffu16.to_le_bytes());
    board.drive_gpio(2, Some(true)).unwrap();
    board.set_adc_voltage(0, 1.25).unwrap();
    BoardControl::push_uart_rx_paced(&mut board, 0, b'A');
    BoardSystem::run_until(&mut board, Tick(20));
    let bytes = board.save_state().unwrap();
    println!("Arduino UNO saved bytes: {}", bytes.len());
    let mut restored = ArduinoUnoSystem::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(restored.host_adc_millivolts(0), Some(1250));
    assert_eq!(restored.external_gpio_drive(), board.external_gpio_drive());
    BoardSystem::run_until(&mut board, Tick(100));
    BoardSystem::run_until(&mut restored, Tick(100));
    assert_eq!(restored.save_state().unwrap(), board.save_state().unwrap());
    assert_eq!(
        restored.fork().unwrap().save_state().unwrap(),
        restored.save_state().unwrap()
    );
}
