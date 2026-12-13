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
        0x40002400, 0x40017400, 0x40020000, 0x40020400, 0x40020800, 0x58025400, 0x58025800,
        0x52000000, 0x58000404, 0x58026400,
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
        0x40000000,
        0x58000000,
        0x58000408,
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
        (0x58000404, "SYSCFG"),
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

#[test]
fn dma_configuration_is_lenient_but_transfers_halt() {
    use essiun_core::board::MmioPolicy;
    for (name, first, stride, count, dest, start) in [
        ("DMA1 stream", 0x4002_0010, 0x18, 8, 0x2400_0000, 1),
        ("DMA2 stream", 0x4002_0410, 0x18, 8, 0x2400_0000, 1),
        ("BDMA channel", 0x5802_5408, 0x14, 8, 0x3800_0000, 1),
        ("MDMA channel", 0x5200_004c, 0x40, 16, 0x2400_0000, 1),
        ("MDMA channel", 0x5200_004c, 0x40, 16, 0x2400_0000, 1 << 16),
    ] {
        for index in 0..count {
            let cr = first + stride * index;
            let mut s = program(&[0x6008, 0x680a, 0x600b, 0x2401]);
            s.cpu_mut().r[0] = 0x40;
            s.cpu_mut().r[1] = cr;
            s.cpu_mut().r[3] = start;
            s.cpu_write32(dest, 0xfeed_beef).unwrap();
            if index == 0 {
                let mut strict = s.fork().unwrap();
                assert!(!strict.step_one());
                assert!(strict.halt_reason().unwrap().contains(name));
                assert_eq!(strict.cpu_read32(dest), Ok(0xfeed_beef));
            }
            s.set_mmio_policy(MmioPolicy::Lenient);
            let count_reg = if stride == 0x40 { cr + 8 } else { cr + 4 };
            for (addr, value) in [
                (count_reg, 4),
                (count_reg + 4, dest + 16),
                (count_reg + 8, dest),
            ] {
                s.cpu_write32(addr, value).unwrap();
                assert_eq!(s.cpu_read32(addr), Ok(value));
            }
            assert!(s.step_one() && s.step_one());
            assert_eq!(s.cpu().r[2], 0x40);
            assert!(!s.step_one(), "{name} {index}");
            let reason = s.halt_reason().unwrap();
            assert!(
                reason.contains(&format!("{name} {index}")) && reason.contains("transfer"),
                "{reason}"
            );
            assert_eq!(s.cpu().r[4], 0);
            assert_eq!(s.cpu_read32(dest), Ok(0xfeed_beef));
            assert_eq!(s.cpu_read32(cr), Ok(0x40));
        }
    }
}

#[test]
fn mdma_swrq_respects_byte_and_halfword_lanes() {
    use essiun_core::board::MmioPolicy;
    for store in [0x7008, 0x8008] {
        let mut s = program(&[store, store, 0x2401]);
        s.set_mmio_policy(MmioPolicy::Lenient);
        s.cpu_mut().r[0] = 1;
        s.cpu_mut().r[1] = 0x5200_004c + if store == 0x7008 { 1 } else { 4 };
        assert!(s.step_one());
        s.cpu_mut().r[1] = 0x5200_004e;
        assert!(!s.step_one());
        assert!(s.halt_reason().unwrap().contains("MDMA channel 0"));
    }
}
