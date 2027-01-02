//! The OTP example of pico-examples on the built-in ROM functions and on the real boot ROM.
use mimop::time::Tick;
use mimop_rp2350::bootrom::{BootMode, BootRom};
use mimop_rp2350::system::Rp2350System;

fn hello_otp(mut sys: Rp2350System, ticks: u64) {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let elf = mimop_testkit::firmware::build_sdk_fixture(manifest, "pico2", "hello_otp");
    let Some(elf) = elf else { return };
    sys.load_elf(&elf).unwrap();
    sys.run_until(Tick(ticks));
    // The SDK ends with BKPT 0 when main returns.
    assert_eq!(
        sys.halt_reason(),
        Some("core0 cpu error: Breakpoint { imm8: 0 }")
    );
    let output = String::from_utf8_lossy(&sys.periph.uart0.drain_tx()).replace('\r', "");
    assert_eq!(
        output.lines().collect::<Vec<_>>(),
        [
            "ECC Write succeeded",
            "ECC Data read is \"Hello from OTP\"",
            "Raw overwrite of ECC data succeeded",
            "ECC Data read is now \"xello from OTP\"",
            "Overwrite of ECC data failed as expected",
            "Raw Write succeeded",
            "Raw Data read is \"Hello from OTP\"",
            "Raw Overwrite succeeded",
            "Raw Data read is now \"~o~~o~~~oo~o~~\"",
            "OTP Software Lock Done",
            "Locked read failed as expected",
        ]
    );
}

#[test]
fn hello_otp_on_the_built_in_functions() {
    hello_otp(Rp2350System::new(), 20_000_000);
}

// The ROM programs the array through the SBPI bridge, with every instruction emulated.
#[test]
fn hello_otp_on_the_boot_rom() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut sys = Rp2350System::new();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    hello_otp(sys, 40_000_000);
}
