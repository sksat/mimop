use mimop::time::Tick;
use mimop_rp2040::system::Rp2040System;
use mimop_testkit::firmware;

fn check_edges(elf: &[u8], expected: &[u8]) {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).unwrap();

    // Embassy and the SDK take different times to start the oscillator.
    let mut end = 0;
    while sys.periph.io_bank0.read(0x4001_4100) & 0x800 == 0 {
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
    if let Some(fw) = firmware::build_pico_sdk_rp2040(env!("CARGO_MANIFEST_DIR")) {
        check_edges(
            &fw.hello_gpio_irq,
            b"Hello GPIO IRQ\r\nGPIO 2 EDGE_RISE\r\nGPIO 2 EDGE_FALL\r\n",
        );
    }
}
#[test]
fn embassy_gpio_async() {
    if let Some(elf) = firmware::build_embassy(env!("CARGO_MANIFEST_DIR")).map(|fw| fw.gpio_async) {
        check_edges(&elf, b"released\nrise\npressed\nfall\nreleased\n");
    }
}

#[test]
fn bootsel_irq_from_ram() {
    let Some(elf) = firmware::build_sdk_fixture(env!("CARGO_MANIFEST_DIR"), "pico", "bootsel_irq")
    else {
        return;
    };
    let mut s = Rp2040System::new();
    s.load_elf(&elf).unwrap();
    s.run_until(Tick(2_000_000));
    assert!(!s.is_halted(), "{:?}", s.halt_reason());
    assert!(s.is_sleeping(0));
    assert!(!s.resolved_gpio.is_output_high(25));
    s.set_bootsel(true);
    s.run_until(Tick(2_010_000));
    assert!(s.resolved_gpio.is_output_high(25), "{:?}", s.halt_reason());
}

#[test]
fn sdk_dormant_pin() {
    let Some(elf) = firmware::build_sdk_fixture(env!("CARGO_MANIFEST_DIR"), "pico", "dormant_pin")
    else {
        return;
    };
    let mut s = Rp2040System::new();
    s.load_elf(&elf).unwrap();
    s.run_until(Tick(3000000));
    assert!(s.is_dormant(), "{:?}", s.halt_reason());
    s.set_gpio_input(4);
    s.run_until(Tick(5000000));
    assert!(s.resolved_gpio.is_output_high(25), "{:?}", s.halt_reason());
}

#[test]
#[cfg_attr(debug_assertions, ignore = "625 million ticks, run with --release")]
fn sdk_rtc_alarm() {
    let Some(elf) = firmware::build_sdk_fixture(env!("CARGO_MANIFEST_DIR"), "pico", "rtc_alarm")
    else {
        return;
    };
    let mut s = Rp2040System::new();
    s.load_elf(&elf).unwrap();
    s.run_until(Tick(3000000));
    let first = s.periph.rtc.next_due().unwrap().0;
    assert_eq!(first / 125_000_000, 1);
    let alarm = first + 4 * 125_000_000;
    s.run_until(Tick(alarm));
    assert_eq!(s.periph.rtc.read(0x1c) & 63, 4);
    s.step_one();
    assert_eq!(s.periph.rtc.read(0x2c), 1);
    assert_ne!(
        s.core0.scs.nvic.pending() & (1 << 25) | s.core0.cpu.ipsr as u32,
        0
    );
    let before = s.periph.uart0.drain_tx();
    assert!(
        !String::from_utf8_lossy(&before).contains("Alarm Fired"),
        "{}",
        String::from_utf8_lossy(&before)
    );
    s.run_until(Tick(630000000));
    // The SDK exits main with a breakpoint while the final frames are still on the wire.
    let mut now = s.current_tick.0;
    while let Some(due) = s.periph.uart0.next_tx_due(now) {
        now = due;
        s.periph.uart0.commit_due_tx(now);
    }
    let after = s.periph.uart0.drain_tx();
    assert!(
        String::from_utf8_lossy(&after).contains("11:20:05"),
        "{:?} {}",
        s.halt_reason(),
        String::from_utf8_lossy(&after)
    );
}
