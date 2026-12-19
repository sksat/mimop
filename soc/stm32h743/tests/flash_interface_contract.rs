mod common;
use common::*;
#[test]
fn clock_change_and_acr_write() {
    for latency in [1, 2] {
        let mut b = bus();
        assert_eq!(r(&mut b, F), 0x37);
        pll(&mut b);
        w(&mut b, F, 0x20 | latency);
        assert_eq!(r(&mut b, F), 0x20 | latency);
        w(&mut b, R, 0x1050001);
        w(&mut b, R + 16, 3);
        if latency == 2 {
            assert_eq!(b.take_unsupported(), None);
            w(&mut b, F, 1);
        }
        op_limit(&mut b, "latency");
    }
}
#[test]
fn vos0_runs_at_200_mhz_with_two_wait_states() {
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R + 0xf4, 2);
    w(&mut b, 0x5800_042c, 1);
    assert_eq!(b.pwr().vos(), 0);
    w(&mut b, F, 0x22);
    w(&mut b, R, 0x1050001);
    w(&mut b, R + 16, 3);
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(b.rcc().clocks().hclk_hz, 200_000_000);
}
#[test]
fn programming() {
    let mut b = bus();
    for o in [4, 8, 12, 0x18, 0x104, 0x10c] {
        w(&mut b, F + o, 1);
        halt(&mut b, "FLASH");
    }
}

#[test]
fn inclusive_hclk_boundaries() {
    for (scale, ws, mhz) in [
        (3, 0, 45),
        (3, 1, 90),
        (2, 0, 55),
        (2, 1, 110),
        (1, 0, 70),
        (1, 1, 140),
    ] {
        for extra in [0, 1] {
            let mut b = Bus::new(Some(mhz * 1_000_000 + extra), true);
            w(&mut b, P + 12, 2);
            w(&mut b, P + 24, (4 - scale) << 14);
            w(&mut b, R, 0x50001);
            w(&mut b, R + 16, 2);
            w(&mut b, F, ws);
            if extra == 0 {
                assert_eq!(b.take_unsupported(), None)
            } else {
                op_limit(&mut b, "latency")
            }
        }
    }
}

#[test]
fn locked_factory_options() {
    let mut b = bus();
    for bank in [F, F + 0x100] {
        assert_eq!(r(&mut b, bank + 0x18), 1);
        for o in [0x1c, 0x20] {
            assert_eq!(r(&mut b, bank + o), 0x0006_aad0);
        }
        for o in [0x40, 0x44] {
            assert_eq!(r(&mut b, bank + o), 0x1ff0_0800);
        }
        for o in (0x24..=0x3c).step_by(4) {
            assert_eq!(r(&mut b, bank + o), 0);
        }
    }
}
