use essiun_core::{
    board::{BoardControl, BoardSystem},
    board_io::{BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};
use essiun_nucleo_f411re::NucleoF411reSystem;

#[test]
fn host_inputs_round_trip() {
    let mut board = NucleoF411reSystem::new();
    board.drive_gpio(2, Some(true)).unwrap();
    board.set_button("B1", true).unwrap();
    board.set_adc_voltage(4, 1.234).unwrap();
    BoardControl::push_uart_rx_paced(&mut board, 0, b'A');
    let bytes = board.save_state().unwrap();
    println!("Nucleo-F411RE saved bytes: {}", bytes.len());
    let mut restored = NucleoF411reSystem::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(restored.external_gpio_drive(), board.external_gpio_drive());
    assert_eq!(restored.host_adc_millivolts(4), Some(1234));
    assert_eq!(restored.fork().unwrap().save_state().unwrap(), bytes);
    BoardSystem::run_until(&mut board, Tick(3));
    BoardSystem::run_until(&mut restored, Tick(3));
    assert_eq!(restored.save_state().unwrap(), board.save_state().unwrap());
}
