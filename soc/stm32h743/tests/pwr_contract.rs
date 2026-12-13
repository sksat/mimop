mod common;
use common::*;
#[test]
fn latch() {
    let mut b = bus();
    assert_eq!(r(&mut b, P + 12), 0x46);
    assert_eq!(r(&mut b, P + 4), 0x4000);
    w(&mut b, P + 12, 6);
    assert_eq!(r(&mut b, P + 12) & 7, 2);
    assert_eq!(r(&mut b, P + 4), 0x6000);
    w(&mut b, P + 12, 1);
    assert_eq!(r(&mut b, P + 12) & 7, 2);
    w(&mut b, P + 24, 0x8000);
    assert_eq!(r(&mut b, P + 24), 0xa000);
    assert_eq!(r(&mut b, P + 4), 0xa000);
    assert_eq!(b.take_unsupported(), None);
}
#[test]
fn invalid_consumes_write() {
    for v in [1, 3, 0] {
        let mut b = bus();
        w(&mut b, P + 12, v);
        halt(&mut b, "CR3");
        w(&mut b, P + 12, 2);
        assert_eq!(r(&mut b, P + 12) & 7, v);
    }
}

#[test]
fn overdrive_requires_vos1_and_retains_its_encoding() {
    let mut b = bus();
    w(&mut b, R + 0xf4, 2);
    w(&mut b, P + 12, 2);
    w(&mut b, P + 24, 0x8000);
    w(&mut b, 0x5800042c, 1);
    halt(&mut b, "VOS1");
    w(&mut b, P + 24, 0xc000);
    for bit in [1, 0, 1] {
        w(&mut b, 0x5800042c, bit);
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(b.pwr().vos(), 1 - bit as usize);
        assert_eq!(r(&mut b, P + 24), 0xe000);
        assert_eq!(r(&mut b, P + 4) & 0xe000, 0xe000);
    }
    w(&mut b, P + 24, 0x4000);
    halt(&mut b, "ODEN");
}

#[test]
fn poll_actvosrdy_after_ldo_selection() {
    let mut b = bus();
    assert_eq!(r(&mut b, P + 4) & (1 << 13), 0);
    w(&mut b, P + 12, 2);
    assert!((0..16).any(|_| r(&mut b, P + 4) & (1 << 13) != 0));
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn poll_vosrdy_after_voltage_selection() {
    let mut b = bus();
    w(&mut b, P + 12, 2);
    assert_eq!(r(&mut b, P + 24) & (1 << 13), 0);
    w(&mut b, P + 24, 0xc000);
    assert!((0..16).any(|_| r(&mut b, P + 24) & (1 << 13) != 0));
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn upper_lanes_do_not_consume_supply_selection() {
    let mut b = bus();
    b.write8(&(), P + 13, 3).unwrap();
    assert_eq!(r(&mut b, P + 12), 0x346);
    assert_eq!(r(&mut b, P + 4), 0x4000);
    b.write8(&(), P + 12, 1).unwrap();
    halt(&mut b, "BYPASS");
    b.write8(&(), P + 13, 2).unwrap();
    assert_eq!(r(&mut b, P + 12), 0x241);
    assert_eq!(b.take_unsupported(), None);
}
