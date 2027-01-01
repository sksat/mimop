//! RP2040 §2.6.3.2 and RP2350 §4.4.1.1. SDK erase/program must flush before readback.
use mimop::time::Tick;
use mimop_rp2350::system::Rp2350System;

#[test]
fn sdk_flash_program_readback() {
    let Some(fw) = mimop_testkit::firmware::build_sdk_fixture(
        env!("CARGO_MANIFEST_DIR"),
        "pico2",
        "flash_program",
    ) else {
        return;
    };
    let mut sys = Rp2350System::new();
    sys.load_elf(&fw).unwrap();
    let mut output = Vec::new();
    while sys.current_tick.0 < 100_000_000 && !sys.is_halted() {
        sys.run_until(Tick(sys.current_tick.0 + 150000));
        output.extend(sys.periph.uart0.drain_tx());
        if output
            .windows(b"Programming successful!".len())
            .any(|w| w == b"Programming successful!")
        {
            return;
        }
    }
    panic!(
        "{:?} {}",
        sys.halt_reason(),
        String::from_utf8_lossy(&output)
    );
}
