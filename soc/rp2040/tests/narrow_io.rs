//! RP2040 §2.1.4. Check every expected/actual pair printed by pico-examples.
use mimop::time::Tick;
use mimop_rp2040::system::Rp2040System;

#[test]
fn narrow_io_write() {
    let Some(elf) = mimop_testkit::firmware::build_sdk_fixture(
        env!("CARGO_MANIFEST_DIR"),
        "pico",
        "narrow_io_write",
    ) else {
        return;
    };
    let mut sys = Rp2040System::new();
    sys.load_elf(&elf).unwrap();
    sys.run_until(Tick(10_000_000));
    let output = String::from_utf8(sys.periph.uart0.drain_tx()).unwrap();
    let mut count = 0;
    for line in output.lines().filter_map(|s| s.strip_prefix("Should be ")) {
        let (expected, actual) = line.split_once(": ").unwrap();
        assert_eq!(expected, actual, "{output}");
        count += 1;
    }
    assert_eq!(count, 5, "{output}");
}
