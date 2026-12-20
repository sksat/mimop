mod common;
use common::*;
#[test]
fn identity_and_boot() {
    let mut b = bus();
    let d = 0x5c001000;
    let s = 0x58000400;
    w(&mut b, R + 0xf4, 2);
    assert_eq!(r(&mut b, d), 0x20036450);
    w(&mut b, d + 4, 0x700007);
    assert_eq!(r(&mut b, d + 4), 0x700007);
    w(&mut b, d + 60, 1);
    assert_eq!(r(&mut b, d + 60), 1);
    assert_eq!(r(&mut b, s + 0x308) >> 16, 0x800);
    assert_eq!(r(&mut b, s + 0x124), 2);
    w(&mut b, s + 44, 1);
    halt(&mut b, "SYSCFG_PWRCR.ODEN");
    for offset in [8, 12, 16, 20] {
        w(&mut b, s + offset, 0xffff1234);
        assert_eq!(r(&mut b, s + offset), 0x1234);
    }
    w(&mut b, R + 0x9c, 2);
    w(&mut b, R + 0x9c, 0);
    assert_eq!(r(&mut b, s + 8), 0);
}

#[test]
fn overdrive_gate_and_limits() {
    const OD: u32 = 0x5800042c;
    for latency in [3, 4] {
        let mut b = bus();
        pll(&mut b);
        w(&mut b, OD, 1);
        w(&mut b, R + 0xf4, 2);
        assert_eq!(r(&mut b, OD), 0);
        w(&mut b, OD, 15);
        assert_eq!(r(&mut b, OD), 1);
        w(&mut b, R + 0xf4, 0);
        assert_eq!(r(&mut b, OD), 0);
        w(&mut b, OD, 0);
        assert_eq!(b.pwr().vos(), 0);
        w(&mut b, R + 0xf4, 2);
        w(&mut b, R + 48, 479 | 512);
        w(&mut b, R, 0x1050001);
        w(&mut b, F, 0x20 | latency);
        w(&mut b, R + 16, 3);
        if latency == 3 {
            op_limit(&mut b, "FLASH_ACR latency");
            continue;
        }
        assert_eq!(b.take_unsupported(), None);
        let c = b.rcc().clocks();
        assert_eq!((c.cpu_hz, c.hclk_hz), (480000000, 240000000));
        w(&mut b, OD, 0);
        op_limit(&mut b, "VOS");
    }
}

#[test]
fn compensation_requires_csi_and_survives_clock_gating() {
    let mut b = bus();
    let cc = 0x58000420;
    w(&mut b, R + 0xf4, 2);
    w(&mut b, cc, 0x100);
    assert_eq!(r(&mut b, cc), 0);
    w(&mut b, cc, 1);
    assert_eq!(r(&mut b, cc), 0x101);
    w(&mut b, R, 1);
    assert_eq!(r(&mut b, cc), 1);
    w(&mut b, R + 0xf4, 0);
    w(&mut b, cc, 0);
    w(&mut b, R, 0x81);
    w(&mut b, R + 0xf4, 2);
    assert_eq!(r(&mut b, cc), 0x101);
    w(&mut b, R + 0x9c, 2);
    w(&mut b, R + 0x9c, 0);
    assert_eq!(r(&mut b, cc), 0);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn gpv_and_pmcr_storage() {
    use essiun_core::state::SaveState;
    use essiun_stm32h743::system::Stm32h743System;
    let mut sys = Stm32h743System::new(None);
    let b = sys.bus_mut();
    w(b, R + 0xf4, 2);
    let regs = [
        (0x58000404, 0x0300_0000, 0x0fe003ff),
        (0x51001fd0, 0x04, 0),
        (0x51001fe0, 0x00, 0),
        (0x51001fe4, 0xb4, 0),
        (0x51001fe8, 0x2b, 0),
        (0x51001fec, 0x00, 0),
        (0x51001ff0, 0x0d, 0),
        (0x51001ff4, 0xf0, 0),
        (0x51001ff8, 0x05, 0),
        (0x51001ffc, 0xb1, 0),
        (0x51008008, 0, 3),
        (0x51008024, 0, 1),
        (0x5100202c, 0, 1),
        (0x51008108, 0, 3),
        (0x51044024, 0, 1),
        (0x51042028, 0, 3),
        (0x51047100, 0, 15),
        (0x51047104, 0, 15),
        (0x51047108, 0, 3),
    ];
    for (a, reset, mask) in regs {
        assert_eq!(r(b, a), reset);
        w(b, a, !0);
        assert_eq!(r(b, a), reset | mask);
    }
    let bytes = sys.save_state().unwrap();
    let mut other = Stm32h743System::new(None);
    other.restore_state(&bytes).unwrap();
    for (a, reset, mask) in regs {
        assert_eq!(r(other.bus_mut(), a), reset | mask);
    }
    let b = other.bus_mut();
    b.write8(&(), 0x51008109, 0).unwrap();
    assert_eq!(r(b, 0x51008108), 3);
    w(b, R + 0x9c, 2);
    w(b, R + 0x9c, 0);
    assert_eq!(r(b, 0x58000404), 0x0300_0000);
    assert_eq!(r(b, 0x51008108), 3);
    for a in [0x5100800c, 0x51018108, 0x510ffffc] {
        assert!(other.bus_mut().read32(&(), a).is_err());
        assert!(
            essiun_stm32h743::silicon_map::unmodelled_reason(a)
                .unwrap()
                .contains("AXI")
        );
    }
}
