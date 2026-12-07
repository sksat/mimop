use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::{BoardInput, BoardSignals};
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
