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
