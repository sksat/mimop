use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_core::state::{SaveState, StateError};
use essiun_core::time::Tick;
use essiun_xiao_rp2040::XiaoRp2040System;

#[test]
fn xiao_host_inputs_survive_restore() {
    let mut board = XiaoRp2040System::new();
    board.drive_gpio(3, Some(true)).unwrap();
    board.set_adc_voltage(1, 1.8).unwrap();
    board.set_button("bootsel", true).unwrap();
    BoardControl::push_uart_rx_paced(&mut board, 0, b'Z');
    let bytes = board.save_state().unwrap();
    let mut restored = XiaoRp2040System::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    assert_eq!(restored.external_gpio_drive(), board.external_gpio_drive());
    assert_eq!(restored.host_adc_millivolts(1), Some(1800));
    assert!(restored.bootsel_pressed());
    BoardSystem::run_until(&mut board, Tick(30));
    BoardSystem::run_until(&mut restored, Tick(30));
    assert_eq!(restored.save_state().unwrap(), board.save_state().unwrap());
    assert_eq!(
        restored.fork().unwrap().save_state().unwrap(),
        restored.save_state().unwrap()
    );
}

#[test]
fn circuit_is_not_serialized() {
    let mut board = XiaoRp2040System::new();
    board
        .load_circuit(&essiun_xiao_rp2040::circuit::graph::CircuitGraph {
            devices: vec![],
            connections: vec![],
        })
        .unwrap();
    assert!(matches!(
        board.save_state(),
        Err(StateError::Unsupported(_))
    ));
}
