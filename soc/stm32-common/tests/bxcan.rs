//! RM0390 §§30.4–30.9 and Table 218. RM0008 §24.2, RM0351 §46.
use mimop::can::*;
use mimop_stm32_common::ip::bxcan::*;
fn controller() -> BxCan {
    let mut c = BxCan::new(1);
    c.clock(0, 1, 0, 1, 1, 0, false);
    c
}
fn wr(c: &mut BxCan, o: u32, v: u32) {
    c.access(0, o, Some(v)).unwrap();
}
fn rd(c: &mut BxCan, o: u32) -> u32 {
    c.access(0, o, None).unwrap()
}
fn run(c: &mut BxCan, t: u64) {
    while let Some(d) = c.due().filter(|d| d.0 <= t) {
        c.service(d.0)
    }
}
#[test]
fn reset_and_loopback() {
    let mut c = controller();
    assert_eq!(
        [0, 4, 8, 28].map(|o| rd(&mut c, o)),
        [0x10002, 0xc02, 0x1c000000, 0x1230000]
    );
    wr(&mut c, 28, 0);
    assert_eq!(rd(&mut c, 28), 0x1230000);
    wr(&mut c, 0, 1);
    wr(&mut c, 28, 0xc0000000);
    wr(&mut c, 0x21c, !0);
    assert_eq!(rd(&mut c, 0x21c), 0x3fff);
    wr(&mut c, 0x200, 0);
    wr(&mut c, 20, 3);
    wr(&mut c, 0, 128);
    run(&mut c, 32);
    assert_eq!(rd(&mut c, 4) & 1, 1);
    run(&mut c, 33);
    assert_eq!(rd(&mut c, 4) & 1, 0);
    wr(&mut c, 0x184, 0x108);
    wr(&mut c, 0x180, 1);
    wr(&mut c, 0x188, 42);
    run(&mut c, 60);
    let bytes = postcard::to_allocvec(&c).unwrap();
    let mut other = postcard::from_bytes(&bytes).unwrap();
    run(&mut c, 800);
    run(&mut other, 800);
    assert_eq!(postcard::to_allocvec(&c), postcard::to_allocvec(&other));
    assert_eq!(rd(&mut c, 8) & 15, 3);
    assert_eq!(rd(&mut c, 0x1b8), 0);
    let stamp = rd(&mut c, 0x184) >> 16;
    assert_eq!(rd(&mut c, 0x1bc) >> 16, (stamp as u16).swap_bytes() as u32);
    assert_eq!(c.irqs(0), [true, true, false, false]);
    wr(&mut c, 8, 1);
    wr(&mut c, 12, 32);
    assert_eq!(c.irqs(0), [false; 4]);
}
#[test]
fn priorities_abort_and_no_ack() {
    let mut c = controller();
    for (o, v) in [
        (0, 1),
        (28, 0),
        (0x190, 1),
        (0x180, 1 << 21 | 1),
        (0x1a0, 2 << 21 | 1),
    ] {
        wr(&mut c, o, v)
    }
    assert_eq!(rd(&mut c, 8), 0x82000000);
    wr(&mut c, 8, 1 << 23);
    assert_eq!(rd(&mut c, 8) >> 16 & 15, 1);
    wr(&mut c, 0, 16);
    run(&mut c, 1000);
    assert_eq!(rd(&mut c, 8) & 0xffff, 0x909);
    assert_eq!(rd(&mut c, 24), 0x100030);
}
#[test]
fn filter_priority_and_overrun() {
    let mut c = controller();
    for (o, v) in [
        (0, 1),
        (28, 0x40000000),
        (0x204, 2),
        (0x20c, 2),
        (0x214, 2),
        (0x21c, 3),
        (0x24c, 2),
        (0x200, 0),
        (0, 0),
    ] {
        wr(&mut c, o, v)
    }
    for i in 1..=4 {
        wr(&mut c, 0x184, i);
        wr(&mut c, 0x180, 3);
        run(&mut c, i as u64 * 400)
    }
    assert_eq!(rd(&mut c, 16), 27);
    assert_eq!(rd(&mut c, 0x1c4), 0x100);
    assert_eq!(rd(&mut c, 12), 0);
}
#[test]
fn error_confinement() {
    let mut c = controller();
    wr(&mut c, 0, 1);
    wr(&mut c, 28, 0);
    wr(&mut c, 0, 64);
    run(&mut c, 33);
    wr(&mut c, 0x180, 1);
    for _ in 0..32 {
        c.fault_next(0, Fault::Crc);
        c.service(c.due().unwrap().0);
        c.service(c.due().unwrap().0);
    }
    assert_eq!(rd(&mut c, 24) & 7, 7);
    wr(&mut c, 8, 128);
    c.service(c.due().unwrap().0);
    assert_eq!(rd(&mut c, 24), 0);
}
