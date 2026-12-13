mod common;
use common::*;
use essiun_core::lenient_mmio::{LenientMmio, LenientPolicy};
use essiun_stm32h743::{
    lenient_policy::Stm32Policy, lenient_reset_values::RESET_VALUES, silicon_map::*,
};
#[test]
fn strict_and_lenient() {
    let mut b = bus();
    let p = Stm32Policy::new();
    let mut m = LenientMmio::with_reset_values(RESET_VALUES);
    for a in [
        0x40000000, 0x40020000, 0x40020400, 0x40020800, 0x58025400, 0x58025800, 0x52000000,
        0x58000000, 0x58000408, 0x58026400,
    ] {
        assert!(b.read32(&(), a).is_err());
        assert!(unmodelled_silicon(a));
        assert!(p.write(&mut m, a, 4, 123, 0, 0));
        assert_eq!(p.read(&mut m, a, 4, 1, 0), Some(123));
    }
    for a in [
        0x42000000,
        0x22000000,
        R,
        R + 0x70,
        R + 0x74,
        0x58000420,
        P,
        U,
        F,
        0x1ff00000,
    ] {
        assert!(!p.claims(a));
    }
    assert!(unmodelled_silicon(0x1ff00000));
    assert!(!unmodelled_silicon(0x42000000));
}

#[test]
fn named_strict_diagnostics_and_reset_lanes() {
    let p = Stm32Policy::new();
    let mut m = LenientMmio::with_reset_values(RESET_VALUES);
    let spi = 0x40003808;
    assert_eq!(p.read(&mut m, spi, 4, 0, 0), Some(0x70007));
    assert!(p.write(&mut m, spi + 1, 1, 0xab, 1, 0));
    assert_eq!(p.read(&mut m, spi, 4, 2, 0), Some(0x7ab07));
    for (a, name) in [
        (spi, "SPI2"),
        (0x58000408, "SYSCFG"),
        (0x1ff00000, "System memory"),
        (0x58004000, "RTC"),
    ] {
        assert!(unmodelled_reason(a).unwrap().contains(name));
    }
}
#[test]
fn firmware_spi2_access() {
    use essiun_core::board::MmioPolicy;
    let mut s = common::program(&[0x6008, 0x680a]);
    s.cpu_mut().r[1] = 0x40003800;
    s.cpu_mut().r[0] = 42;
    let mut lenient = s.fork().unwrap();
    assert!(!s.step_one());
    assert!(s.halt_reason().unwrap().contains("SPI2"));
    lenient.set_mmio_policy(MmioPolicy::Lenient);
    assert!(lenient.step_one() && lenient.step_one());
    assert_eq!(lenient.cpu().r[2], 42);
    assert_eq!(lenient.lenient_mmio_warnings().len(), 1);
}
