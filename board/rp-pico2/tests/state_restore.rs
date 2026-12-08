use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_core::fault::UartLineError;
use essiun_core::state::SaveState;
use essiun_rp_pico2::Pico2System;

#[test]
fn host_inputs_and_canonical_state() {
    let mut a = Pico2System::new();
    a.drive_gpio(1, Some(true)).unwrap();
    a.set_adc_voltage(0, 1.65).unwrap();
    a.push_uart_rx_paced(0, 0x5a);
    a.run_until(essiun_core::time::Tick(20));
    let bytes = a.save_state().unwrap();
    eprintln!("rp-pico2 state bytes: {}", bytes.len());
    let mut b = Pico2System::new();
    b.restore_state(&bytes).unwrap();
    assert_eq!(b.save_state().unwrap(), bytes);
    assert_eq!(b.external_gpio_drive(), a.external_gpio_drive());
    assert_eq!(b.host_adc_millivolts(0), Some(1650));
    a.run_until(essiun_core::time::Tick(40));
    b.run_until(essiun_core::time::Tick(40));
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
    assert_eq!(
        a.fork().unwrap().save_state().unwrap(),
        a.save_state().unwrap()
    );
    let mut fork = a.fork().unwrap();
    fork.drive_gpio(1, Some(false)).unwrap();
    assert_ne!(fork.external_gpio_drive(), a.external_gpio_drive());
}

#[test]
fn uart_error_pending_frame_restores_with_error_bits() {
    let mut board = Pico2System::new();
    board.soc_mut().periph.uart0.write(0x030, 0x301);
    board.soc_mut().periph.uart0.write(0x02c, 1 << 1);
    board
        .soc_mut()
        .periph
        .uart0
        .set_rx_baud_override(Some(115_200));
    let essiun_core::board::UartRxAccept::Accepted {
        due_tick: Some(due),
    } = board.push_uart_rx_paced_error(0, b'P', UartLineError::Parity)
    else {
        panic!()
    };
    let bytes = board.save_state().unwrap();
    let mut restored = Pico2System::new();
    restored.restore_state(&bytes).unwrap();
    board.soc_mut().periph.uart0.commit_due_rx(due);
    restored.soc_mut().periph.uart0.commit_due_rx(due);
    assert_eq!(board.save_state().unwrap(), restored.save_state().unwrap());
    assert_eq!(
        board.soc_mut().periph.uart0.read_dr(),
        u32::from(b'P') | (1 << 9)
    );
    assert_eq!(
        restored.soc_mut().periph.uart0.read_dr(),
        u32::from(b'P') | (1 << 9)
    );
}
