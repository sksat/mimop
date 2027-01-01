use mimop::{
    board::{Board, LedStates},
    board_io::{BoardInput, BoardSignals},
    time::Tick,
};
use mimop_nrf52840_dk::Nrf52840Dk;
use mimop_testkit::firmware::build_nrf;
fn boot(fixture: &str, bin: &str) -> Option<Nrf52840Dk> {
    let elf = build_nrf(env!("CARGO_MANIFEST_DIR"), fixture, bin)?;
    let mut b = Nrf52840Dk::default();
    b.load_elf(&elf).unwrap();
    Some(b)
}
fn led(b: &mut Nrf52840Dk, t: u64, on: bool) {
    b.run_until(Tick(t));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    assert_eq!(
        b.led_states(),
        LedStates::Quad([on, false, false, false]),
        "{}",
        b.debug_summary()
    );
}
#[test]
fn monotonic() {
    for bin in ["mono-rtc", "mono-timer"] {
        let Some(mut b) = boot("firmware-hal", bin) else {
            return;
        };
        for n in 0..3 {
            led(&mut b, n * 64_000_000 + 120_000, n % 2 == 0);
            led(&mut b, (n + 1) * 64_000_000 - 5000, n % 2 == 0);
        }
        assert!(b.executed() < 100_000);
    }
}
#[test]
fn button() {
    let Some(mut b) = boot("firmware-embassy", "button") else {
        return;
    };
    led(&mut b, 64_000 + 50_000, false);
    b.set_button("B1", true).unwrap();
    led(&mut b, 64_000 + 100_000, true);
    b.set_button("B1", false).unwrap();
    led(&mut b, 64_000 + 150_000, false);
    b.drive_gpio(47, Some(true)).unwrap();
    assert_ne!(b.gpio_pad_levels().unwrap() & (1 << 47), 0);
}
#[test]
fn gpiote() {
    let Some(mut b) = boot("firmware-hal", "gpiote-demo") else {
        return;
    };
    led(&mut b, 50_000, false);
    b.set_button("B2", true).unwrap();
    led(&mut b, 50_005, true);
    b.set_button("B1", true).unwrap();
    led(&mut b, 3_500_000, false);
    b.set_button("B1", false).unwrap();
    b.set_button("B3", true).unwrap();
    led(&mut b, 7_000_000, true);
}
#[test]
// PS v1.1 §§6.16, 6.20. TIMER0 COMPARE0 drives RADIO DISABLE over PPI.
fn radio_disabled_irq() {
    let Some(mut b) = boot("firmware-hal", "ppi-demo") else {
        return;
    };
    let message = b"We hit the RADIO disabled interrupt";
    for (tick, expected) in [(4_000_000, false), (4_400_000, true)] {
        b.run_until(Tick(tick));
        assert!(!b.is_halted(), "{}", b.debug_summary());
        assert_eq!(
            b.soc_mut()
                .bus
                .ram
                .windows(message.len())
                .any(|w| w == message),
            expected
        );
    }
}
#[test]
fn polling() {
    let Some(mut b) = boot("firmware-button", "blinky-button-demo") else {
        return;
    };
    for (i, high) in [true, false, true].into_iter().enumerate() {
        b.drive_gpio(13, Some(high)).unwrap();
        b.run_until(Tick(20_000 + i as u64 * 1000));
        assert!(!b.is_halted(), "{}", b.debug_summary());
        assert_eq!(b.gpio_output_state().output & (1 << 17) != 0, high);
    }
}

// PS v1.1 §§5.3.3 and 6.10.2.
#[test]
fn system_off_button() {
    let Some(mut b) = boot("firmware-hal", "power-off") else {
        return;
    };
    led(&mut b, 100_000, false);
    let count = b.executed();
    led(&mut b, 200_000, false);
    assert_eq!(b.executed(), count);
    b.set_button("B1", true).unwrap();
    led(&mut b, 300_000, true);
}

// PS v1.1 §6.36.2.
#[test]
fn watchdog_sleep_then_debug_halt() {
    use mimop::{bus::BusAccessor, debug::DebugTarget};
    let Some(mut b) = boot("firmware-hal", "watchdog-pause") else {
        return;
    };
    b.run_until(Tick(100_000));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    let s = b.soc_mut();
    assert_eq!(s.bus.read32(&(), 0x40000400).unwrap(), 0);
    assert_eq!(s.bus.read32(&(), 0x40010400).unwrap(), 1);
    s.halt(0);
    b.run_until(Tick(140_000));
    assert_eq!(b.soc_mut().bus.read32(&(), 0x40000400).unwrap(), 2);
}

// PS v1.1 §6.17.2, table 72.
#[test]
fn running_pwm_mode() {
    use mimop::bus::BusAccessor;
    let Some(mut b) = boot("firmware-hal", "pwm-mode") else {
        return;
    };
    b.run_until(Tick(100_000));
    assert!(!b.is_halted(), "{}", b.debug_summary());
    assert_eq!(b.soc_mut().bus.read32(&(), 0x4001c504).unwrap(), 1);
}

// PS v1.1 §§6.23.1.2, 6.23.6.
#[test]
fn internal_adc_bias() {
    let Some(mut b) = boot("firmware-hal", "adc-pull") else {
        return;
    };
    led(&mut b, 900_000, true);
}

// PS v1.1 §6.18.1, table 76.
#[test]
fn encoder_turn() {
    let Some(mut b) = boot("firmware-hal", "encoder") else {
        return;
    };
    led(&mut b, 100_000, false);
    for (i, (pin, level)) in [(3, true), (2, true), (3, false), (2, false)]
        .into_iter()
        .enumerate()
    {
        b.drive_gpio(pin, Some(level)).unwrap();
        led(&mut b, 110_000 + i as u64 * 10_000, i == 3);
    }
}

// PS v1.1 §§6.12 and 6.5.2.
#[test]
fn comparator_wake() {
    let Some(mut b) = boot("firmware-hal", "compare") else {
        return;
    };
    b.set_adc_voltage(0, 1.0).unwrap();
    led(&mut b, 100_000, false);
    b.set_adc_voltage(0, 2.5).unwrap();
    led(&mut b, 200_000, true);
}

// PS v1.1 §6.7.
#[test]
fn ecb_vectors() {
    if let Some(mut b) = boot("firmware-hal", "ecb") {
        led(&mut b, 100_000, true)
    }
}

// PS v1.1 §6.11.8.
#[test]
fn i2s_stream() {
    if let Some(mut b) = boot("firmware-hal", "i2s") {
        led(&mut b, 100_000, true)
    }
}

// PS v1.1 §6.35.11.1.
#[test]
fn iso_dma() {
    if let Some(mut b) = boot("firmware-hal", "iso") {
        led(&mut b, 100_000, true)
    }
}

// PS v1.1 §§6.35.7.1–3.
#[test]
fn usb_suspend_firmware() {
    if let Some(mut b) = boot("firmware-hal", "resume") {
        b.usb().unwrap().set_cable(true);
        led(&mut b, 100_000, false);
        b.soc_mut().usb_suspend(128000, 128000).unwrap();
        led(&mut b, 230_000, false);
        assert!(b.soc_mut().usb_wakeup_asserted());
        b.soc_mut().usb_resume().unwrap();
        led(&mut b, 400_000, true);
    }
}

// PS v1.1 §§6.4, 6.6, 6.14, 6.15, 6.19, 6.20, 6.28.
#[test]
fn peripheral_firmware() {
    let Some(mut b) = boot("firmware-hal", "peripherals") else {
        return;
    };
    b.set_temperature(-2.25).unwrap();
    b.soc_mut().bus.push_pdm_frame(12, -34);
    b.soc_mut().bus.set_nfc_field(true);
    led(&mut b, 500000, true);
    let air = b.soc_mut().bus.take_transmissions();
    assert_eq!(&air.packets[0].bytes[4..10], &[0xa7, 6, 0x21, 0, 9, 1]);
}
