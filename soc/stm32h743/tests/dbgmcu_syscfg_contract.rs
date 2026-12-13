mod common;
use common::*;
#[test]
fn identity_and_boot() {
    let mut b = bus();
    let d = 0x5c001000;
    let s = 0x58000400;
    assert_eq!(r(&mut b, d), 0x20036450);
    w(&mut b, d + 4, 0x700007);
    assert_eq!(r(&mut b, d + 4), 0x700007);
    w(&mut b, d + 60, 1);
    assert_eq!(r(&mut b, d + 60), 1);
    assert_eq!(r(&mut b, s + 0x308) >> 16, 0x800);
    assert_eq!(r(&mut b, s + 0x124), 2);
    w(&mut b, s + 44, 1);
    halt(&mut b, "SYSCFG_PWRCR.ODEN");
    assert!(b.read32(&(), s + 8).is_err());
}
