use mimop::{
    board::{Board, BoardInput, BoardSignals},
    state::SaveState,
    time::Tick,
};
use mimop_nrf52840_dk::Nrf52840Dk;
use mimop_testkit::firmware::build_nrf;
#[test]
fn embassy() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-embassy", "analog") else {
        return;
    };
    let mut b = Nrf52840Dk::default();
    b.set_adc_voltage(0, 1.8).unwrap();
    b.load_elf(&elf).unwrap();
    b.run_until(Tick(100000));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    let mut a = Nrf52840Dk::default();
    a.load_elf(&elf).unwrap();
    a.restore_state(&b.save_state().unwrap()).unwrap();
    b.run_until(Tick(800000));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    assert_ne!(
        b.gpio_output_state().output & 16384,
        0,
        "{}",
        b.debug_summary()
    );
    let mut high = 0;
    while a.current_tick() < Tick(800000) {
        assert!(a.step_one(), "{}", a.debug_summary());
        if a.current_tick().0 > 800000 - 16384 && a.gpio_pad_levels().unwrap() & 8192 != 0 {
            high += 1
        }
    }
    assert_eq!(high, 8192);
    assert!(a.save_state().unwrap() == b.save_state().unwrap());
    b.run_until(Tick(1100000));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    assert_ne!(
        b.gpio_output_state().output & 32768,
        0,
        "{}",
        b.debug_summary()
    );
}
#[test]
fn hal() {
    for bin in ["wdt-demo", "pwm-blinky-demo"] {
        let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-hal", bin) else {
            return;
        };
        let mut b = Nrf52840Dk::default();
        b.load_elf(&elf).unwrap();
        b.run_until(Tick(100000));
        assert!(!b.is_halted(), "{bin} {}", b.debug_summary());
        if bin == "wdt-demo" {
            b.set_button("B1", true).unwrap();
            b.run_until(Tick(110000));
            b.set_button("B1", false).unwrap();
            b.run_until(Tick(130000));
            assert_eq!(
                b.gpio_output_state().output & 8192,
                0,
                "{}",
                b.debug_summary()
            );
        } else {
            let mut levels = 0;
            for _ in 0..140000 {
                assert!(b.step_one(), "{}", b.debug_summary());
                levels |= if b.gpio_pad_levels().unwrap() & 8192 != 0 {
                    1
                } else {
                    2
                };
            }
            assert_eq!(levels, 3, "{}", b.debug_summary());
        }
    }
}

#[test]
fn hal_measurements() {
    let Some(elf) = build_nrf(env!("CARGO_MANIFEST_DIR"), "firmware-hal", "measurements") else {
        return;
    };
    let mut b = Nrf52840Dk::default();
    b.load_elf(&elf).unwrap();
    b.set_adc_voltage(0, 1.65).unwrap();
    b.run_until(Tick(900000));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    assert_ne!(
        b.gpio_output_state().output & 8192,
        0,
        "{}",
        b.debug_summary()
    );
}
