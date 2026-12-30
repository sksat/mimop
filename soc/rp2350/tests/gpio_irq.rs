use mimop::time::Tick;
use mimop_rp2350::system::Rp2350System;
use mimop_testkit::firmware;

fn check_edges(elf: &[u8], expected: &[u8]) {
    let mut sys = Rp2350System::new();
    sys.load_elf(elf).unwrap();

    // Embassy and the SDK take different times to start the oscillator.
    let mut end = 0;
    while sys.periph.io_bank0.read(0x4002_8248) & 0x800 == 0 {
        end += 50_000;
        sys.run_until(Tick(end));
        assert!(
            !sys.is_halted() && end < 25_000_000,
            "GPIO2 never armed {:?}",
            sys.halt_reason()
        );
    }
    for input in [4, 0] {
        sys.set_gpio_drive(if input == 4 { 12 } else { 4 }, input);
        end += 400_000;
        sys.run_until(Tick(end));
        assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    }
    let bytes = sys.periph.uart0.drain_tx();
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        String::from_utf8_lossy(expected)
    );
}

#[test]
fn hello_gpio_irq() {
    if let Some(fw) = firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")) {
        check_edges(
            &fw.hello_gpio_irq,
            b"Hello GPIO IRQ\r\nGPIO 2 EDGE_RISE\r\nGPIO 2 EDGE_FALL\r\n",
        );
    }
}
#[test]
fn embassy_gpio_async() {
    if let Some(elf) = firmware::build_rp2350_embassy_gpio(env!("CARGO_MANIFEST_DIR")) {
        check_edges(&elf, b"released\nrise\npressed\nfall\nreleased\n");
    }
}

#[test]
fn bootsel_irq_from_ram() {
    let Some(elf) = firmware::build_sdk_fixture(env!("CARGO_MANIFEST_DIR"), "pico2", "bootsel_irq")
    else {
        return;
    };
    let mut s = Rp2350System::new();
    s.load_elf(&elf).unwrap();
    s.run_until(Tick(2_000_000));
    assert!(!s.is_halted(), "{:?}", s.halt_reason());
    assert!(s.is_wfi_sleeping(0));
    assert!(!s.resolved_gpio.is_output_high(25));
    s.set_bootsel(true);
    s.run_until(Tick(2_010_000));
    assert!(s.resolved_gpio.is_output_high(25), "{:?}", s.halt_reason());
}
#[test]
fn sdk_dormant_pin() {
    let Some(elf) = firmware::build_sdk_fixture(env!("CARGO_MANIFEST_DIR"), "pico2", "dormant_pin")
    else {
        return;
    };
    let mut s = Rp2350System::new();
    s.load_elf(&elf).unwrap();
    s.run_until(Tick(3000000));
    assert!(s.is_dormant(), "{:?}", s.halt_reason());
    let mut s = s.fork().unwrap();
    s.set_gpio_drive(4, 4);
    s.run_until(Tick(5000000));
    assert!(s.resolved_gpio.is_output_high(25), "{:?}", s.halt_reason());
}
