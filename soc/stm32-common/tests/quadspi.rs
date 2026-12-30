use mimop_core::time::Tick;
use mimop_stm32_common::ip::quadspi::{QuadSpi, Wire, reg::*};
#[derive(Default, Debug, PartialEq)]
struct Trace(Vec<(u32, u8, u8)>);
impl Wire for Trace {
    fn select(&mut self, on: bool) {
        self.0.push((on.into(), 0, 0))
    }
    fn shift(&mut self, b: u32, n: u8, l: u8) -> u32 {
        self.0.push((b, n, l));
        self.0.len() as u32
    }
}
fn setup(cr: u32, len: u32, ccr: u32) -> (QuadSpi, Trace) {
    let (mut q, mut t) = (QuadSpi::default(), Trace::default());
    assert_eq!(q.status(), 0);
    q.set_kernel_ratio(Some((1, 1)));
    for (a, v) in [(CR, cr), (DCR, 24 << 16), (DLR, len - 1), (CCR, ccr)] {
        q.write(a, v, 4, &mut t)
    }
    (q, t)
}
const READ: u32 = 0x0500019f;
const WRITE: u32 = 0x01000102;
#[test]
fn quad_read() {
    let (mut q, mut t) = setup(6 << 24 | 7 << 8 | 1, 36, 0x0720356c);
    assert!(t.0.is_empty());
    q.write(AR, 123, 4, &mut t);
    assert_eq!(q.next_event(), Some(Tick(51 * 7)));
    q.sync(Tick(357), &mut t);
    assert_eq!(
        t.0,
        [(1, 0, 0), (0x6c, 8, 1), (123, 32, 1), (0, 32, 4), (0, 8, 4)]
    );
    assert_eq!(q.status(), 0x120);
    q.sync(Tick(1000), &mut t);
    assert_eq!(q.status(), 0x2024);
    assert_eq!(q.next_event(), None);
    assert_eq!(q.read(DR, 2), 0x605);
    assert_eq!(q.next_event(), None);
    q.read(DR, 2);
    assert_eq!(q.next_event(), Some(Tick(1014)));
    q.sync(Tick(1056), &mut t);
    assert_eq!(q.status(), 0x2026);
    for _ in 0..7 {
        q.read(DR, 4);
    }
    assert_eq!(q.status(), 0x426);
    q.write(FCR, 2, 4, &mut t);
    assert_eq!(q.status(), 0x424);
    q.read(DR, 4);
    assert_eq!(q.status(), 0);
}
#[test]
fn tx_pause() {
    let (mut q, mut t) = setup(1 | 31 << 8 | 1 << 18, 4, WRITE | 0x3400);
    q.write(AR, 1, 4, &mut t);
    assert!(q.irq() && t.0.is_empty());
    q.write(DR, 0x2211, 2, &mut t);
    assert!(!q.irq());
    q.sync(Tick(100), &mut t);
    assert_eq!(q.status(), 36);
    assert_eq!(q.next_event(), None);
    for b in [51, 68] {
        q.write(DR, b, 1, &mut t)
    }
    q.sync(Tick(116), &mut t);
    assert_eq!(q.status(), 6);
    assert_eq!(
        &t.0[3..],
        [(17, 8, 1), (34, 8, 1), (51, 8, 1), (68, 8, 1), (0, 0, 0)]
    );
}
#[test]
fn errors_and_stop() {
    for (a, cmd) in [(1 << 25, WRITE), ((1 << 25) - 1, READ)] {
        let (mut q, mut t) = setup(1, 2, cmd | 0x3400);
        q.write(AR, a, 4, &mut t);
        assert_eq!(q.status() & 33, 1);
        assert!(t.0.is_empty());
    }
    for cr in [0, 3] {
        let (mut q, mut t) = setup(1, 4, READ);
        q.sync(Tick(20), &mut t);
        q.write(CR, cr, 4, &mut t);
        assert_eq!(q.read(CR, 4), cr & 1);
        assert_eq!(q.status(), cr & 2);
        assert_eq!(t.0.last(), Some(&(0, 0, 0)));
    }
    let (q, t) = setup(0, 1, READ);
    assert!(t.0.is_empty() && q.next_event().is_none());
}
#[test]
fn gated_restore() {
    let (mut q, mut t) = setup(1, 7, READ);
    q.set_kernel_ratio(Some((5, 3)));
    q.sync(Tick(31), &mut t);
    q.set_kernel_ratio(None);
    q.sync(Tick(131), &mut t);
    q.set_kernel_ratio(Some((5, 3)));
    assert_eq!(q.next_event(), Some(Tick(142)));
    let mut copy: QuadSpi = postcard::from_bytes(&postcard::to_allocvec(&q).unwrap()).unwrap();
    assert!(copy.valid_saved_state(Tick(131)));
    let mut tail = Trace(t.0.clone());
    for i in 132..=209 {
        copy.sync(Tick(i), &mut tail)
    }
    q.sync(Tick(209), &mut t);
    assert_eq!(t, tail);
    assert_eq!(postcard::to_allocvec(&copy), postcard::to_allocvec(&q));
}
#[test]
fn start_waits_for_the_kernel_clock() {
    let (mut q, mut t) = setup(1, 1, 0);
    q.set_kernel_ratio(None);
    q.write(CCR, READ, 4, &mut t);
    q.sync(Tick(100), &mut t);
    assert!(t.0.is_empty() && q.status() & 32 != 0);
    assert!(q.valid_saved_state(Tick(100)));
    q.set_kernel_ratio(Some((1, 1)));
    q.sync(Tick(200), &mut t);
    assert_eq!(t.0, [(1, 0, 0), (0x9f, 8, 1), (0, 8, 1), (0, 0, 0)]);
}
#[test]
fn unsupported() {
    let (mut q, mut t) = setup(1, 33, READ);
    q.read(DR, 1);
    assert!(q.unsupported().is_some());
    for a in [CCR, AR, DLR, DCR, CR] {
        q.write(a, 0x1010001, 4, &mut t);
        assert!(q.unsupported().is_some())
    }
    let (mut q, mut t) = setup(1, 33, WRITE);
    for _ in 0..8 {
        q.write(DR, 1, 4, &mut t)
    }
    q.write(DR, 1, 1, &mut t);
    assert!(q.unsupported().is_some());
    let (mut q, mut t) = setup(1, 1, WRITE);
    for bit in [14, 27, 28, 29, 31] {
        q.write(CCR, 1 << bit, 4, &mut t);
        assert!(q.unsupported().is_some())
    }
    for (bit, reason) in [(2, "DMAEN"), (3, "TCEN"), (6, "DFM")] {
        q.write(CR, 1 | 1 << bit, 4, &mut t);
        assert_eq!(q.unsupported(), Some(reason))
    }
}

#[test]
fn chip_select_and_length() {
    let (mut q, mut t) = setup(1, 1, 0x106);
    assert_eq!(q.next_event(), Some(Tick(9)));
    q.sync(Tick(9), &mut t);
    assert_eq!(q.status() & 34, 2);
    for (a, v) in [
        (FCR, 2),
        (DLR, u32::MAX),
        (CCR, READ | 0x3400),
        (AR, (1 << 25) - 2),
    ] {
        q.write(a, v, 4, &mut t);
    }
    assert_eq!(q.next_event(), Some(Tick(10)));
    q.sync(Tick(67), &mut t);
    assert_eq!(q.status(), 0x226);
    assert_eq!(q.read(DR, 4) >> 16, 0);
    assert!(q.unsupported().is_none() && q.status() & 32 == 0);
    // RM0433 QUADSPI_DR: only a read with BUSY = 1 stalls, so an empty FIFO does not stop this one.
    assert_eq!(q.read(DR, 4), 0);
    assert!(q.unsupported().is_none() && q.status() & 32 == 0);
    for (a, v) in [(DCR, 31 << 16), (FCR, 2), (AR, u32::MAX)] {
        q.write(a, v, 4, &mut t);
    }
    q.sync(Tick(500), &mut t);
    assert_eq!(q.status(), 0x2024);
}
