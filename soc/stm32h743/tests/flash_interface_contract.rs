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
        halt(&mut b, "latency");
    }
}
#[test]
fn limits() {
    for (vos, limits) in [
        (1, &[70, 140, 210][..]),
        (2, &[55, 110, 165, 225]),
        (3, &[45, 90, 135, 180, 225]),
        (0, &[70, 140, 185, 225, 240]),
    ] {
        for (ws, &mhz) in limits.iter().enumerate() {
            assert_eq!(
                essiun_stm32h743::flash_interface::limit_hz(vos, ws),
                mhz * 1000000
            );
        }
    }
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
                halt(&mut b, "latency")
            }
        }
    }
}
