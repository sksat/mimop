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
    // RM0008 §24.2. The HAL reads CAN2SB to discover the single cell’s bank count.
    assert_eq!(rd(&mut c, 0x200) >> 8 & 63, 14);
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
    // RM0390 §30.9.2. TERR is rc_w1 and RQCP clears the whole group.
    wr(&mut c, 8, 0x108);
    assert_eq!(rd(&mut c, 8) & 0xffff, 1);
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

// RM0390 §30.7.4 Fig. 391–392. Inactive banks still occupy FMI slots.
#[test]
fn short_filters_and_locked_fifo() {
    for list in [false, true] {
        let mut c = controller();
        let key = 0x321 << 5;
        for (o, v) in [
            (0, 1),
            (28, 0x40000000),
            (0x204, if list { 2 } else { 0 }),
            (0x248, 0xffff_ffff),
            (0x24c, if list { key << 16 } else { 0xffff0000 | key }),
            (0x21c, 2),
            (0x200, 0),
            (0, 8),
        ] {
            wr(&mut c, o, v)
        }
        for i in 0..5 {
            wr(&mut c, 0x188, i);
            wr(&mut c, 0x184, 1);
            wr(
                &mut c,
                0x180,
                if i == 0 {
                    0x111 << 21 | 1
                } else {
                    0x321 << 21 | 1
                },
            );
            run(&mut c, 400 * (1 + i as u64));
        }
        assert_eq!(rd(&mut c, 12), 27);
        assert_eq!(rd(&mut c, 0x1b4) >> 8, if list { 5 } else { 3 });
        for i in 1..=3 {
            assert_eq!(rd(&mut c, 0x1b8), i);
            wr(&mut c, 12, 32);
        }
        assert_eq!(rd(&mut c, 12), 24);
        wr(&mut c, 12, 24);
        assert_eq!(rd(&mut c, 12), 0);
    }
}

// RM0390 §§30.4.3, 30.5, 30.8.
#[test]
fn automatic_wake_and_silent_receiver() {
    let mut c = controller();
    wr(&mut c, 20, 0x30000);
    wr(&mut c, 0, 1);
    wr(&mut c, 28, 1 << 31);
    wr(&mut c, 0, 34);
    assert_eq!(rd(&mut c, 4) & 18, 18);
    let f = CanFrame::data(0, false, &[1, 2]).unwrap();
    c.inject(0, 0, f.clone()).unwrap();
    c.service(0);
    assert_eq!(rd(&mut c, 0) & 2, 0);
    assert_eq!(rd(&mut c, 4) & 8, 8);
    assert!(c.irqs(0)[3]);
    run(&mut c, 500);
    assert_eq!(rd(&mut c, 4) & 3, 0);
    wr(&mut c, 4, 8);
    assert!(!c.irqs(0)[3]);
    c.inject(0, 500, f).unwrap();
    run(&mut c, 1000);
    assert_eq!(rd(&mut c, 12) & 3, 0);
}

// RM0390 §§30.6, 30.7.1. Freeze in flight, then abort a successful attempt.
#[test]
fn abort_while_transmitting() {
    let mut c = controller();
    wr(&mut c, 0, 1);
    wr(&mut c, 28, 1 << 30);
    wr(&mut c, 0, 1 << 16);
    wr(&mut c, 0x180, 1);
    run(&mut c, 40);
    let due = c.due().unwrap().0;
    wr(&mut c, 8, 128);
    c.clock(40, 1, 0, 1, 1, 0, true);
    assert_eq!(c.due(), None);
    c.clock(140, 1, 0, 1, 1, 0, false);
    assert_eq!(c.due().unwrap().0, due + 100);
    run(&mut c, due + 100);
    assert_eq!(rd(&mut c, 8) & 15, 3);
}

// RM0390 §§30.5.2–3. Only SILM + LBKM disconnects the transmit pin.
#[test]
fn connected_loopback_drives_tx() {
    for silent in [false, true] {
        let mut c = controller();
        c.connect(0).unwrap();
        wr(&mut c, 0, 1);
        wr(&mut c, 28, 1 << 30 | (silent as u32) << 31);
        wr(&mut c, 0, 0);
        run(&mut c, 33);
        wr(&mut c, 0x180, 1);
        assert_eq!(c.port(0).request.is_some(), !silent);
        if !silent {
            let mut b = CanBus::default();
            let p = c.port(0);
            let id = b.attach(p.timing, false);
            b.inject(id, 33, p.request.unwrap()).unwrap();
            for e in b.run_until(999) {
                c.observe(0, id, &e);
            }
        }
        run(&mut c, 999);
        assert_eq!(rd(&mut c, 8) & 15, 3);
    }
}

// RM0390 §§30.7.1, 30.8. A simultaneous external SOF participates in arbitration.
#[test]
fn local_injection_contends() {
    let mut c = controller();
    wr(&mut c, 0, 1);
    wr(&mut c, 28, 0);
    wr(&mut c, 0, 16);
    wr(&mut c, 0x180, 1 << 21 | 1);
    c.inject(0, 33, CanFrame::data(0, false, &[]).unwrap())
        .unwrap();
    run(&mut c, 500);
    assert_eq!(rd(&mut c, 8) & 15, 5);
}

// RM0390 §§30.4, 30.7.6 and Fig. 396. The eight recessive bits ending a
// transfer and the three intermission bits form one synchronization sequence.
#[test]
fn sync_in_intermission() {
    let mut c = controller();
    wr(&mut c, 0, 1);
    wr(&mut c, 28, 0);
    wr(&mut c, 0, 0);
    c.inject(0, 2, CanFrame::data(1, false, &[]).unwrap())
        .unwrap();
    c.service(2);
    let end = c.due().unwrap().0;
    run(&mut c, end + 8);
    assert_eq!(rd(&mut c, 4) & 1, 1);
    run(&mut c, end + 9);
    assert_eq!(rd(&mut c, 4) & 1, 0);
}
