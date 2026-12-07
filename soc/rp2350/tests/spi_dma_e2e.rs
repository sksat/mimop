use essiun_core::bus::BusAccessor;
use essiun_core::time::Tick;
use essiun_rp2350::system::Rp2350System;

#[test]
fn cpu_programs_spi0_loopback_dma_tx_and_rx() {
    let Some(elf) =
        essiun_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "spi_dma_loopback")
    else {
        essiun_testkit::toolchain::require_toolchain_or_skip("ARM toolchain unavailable");
        return;
    };
    let mut sys = Rp2350System::new();
    sys.load_elf(&elf).unwrap();
    sys.run_until(Tick(100_000));
    assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    assert_eq!(sys.bus.read32(&(), 0x2007_0000).unwrap(), 0x51a0);
    for (i, expected) in [0x12, 0x34, 0x56, 0x78].into_iter().enumerate() {
        assert_eq!(
            sys.bus.read8(&(), 0x2007_0004 + i as u32).unwrap(),
            expected
        );
    }
}
