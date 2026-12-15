mod common;
use common::*;
use essiun_core::time::Tick;
use essiun_stm32h743::usart::UsartId::Lpuart1;
const L: u32 = 0x58000c00;
#[test]
fn kernels() {
    let mut b = bus().with_lse(32768);
    w(&mut b, P, 256);
    w(&mut b, R + 0x70, 1);
    w(&mut b, R + 32, 5 << 4);
    w(&mut b, R, 0x81);
    w(&mut b, R + 244, 8);
    w(&mut b, L + 12, 874);
    for (sel, div) in [(0, 4), (3, 1), (4, 16), (5, 64000000)] {
        w(&mut b, R + 88, sel);
        let den = if sel == 5 { 32768 } else { 1 };
        assert_eq!(
            b.usart(Lpuart1).frame_ticks(),
            Some((8740u64 * div).div_ceil(256 * den))
        );
    }
    w(&mut b, L, 129);
    assert!(b.irq_line(142));
    assert_eq!(b.take_unsupported(), None);
    w(&mut b, R + 88, 6);
    halt(&mut b, "LPUART1SEL");
}
#[test]
fn continuous_fractional_pll() {
    for sel in [1, 2] {
        let mut b = bus();
        w(&mut b, R + 40, 32 << (4 + sel * 8));
        w(&mut b, R + 44, 0x1ff0440);
        w(&mut b, R + 48 + 8 * sel, 199 | (2 << 16));
        w(&mut b, R + 52 + 8 * sel, 1235 << 3);
        w(&mut b, R + 44, 0x1ff0550);
        w(&mut b, R, 1 | (1 << (24 + 2 * sel)));
        w(&mut b, R + 88, sel);
        w(&mut b, R + 244, 8);
        w(&mut b, L + 12, 12345);
        w(&mut b, L, 9);
        assert_eq!(b.take_unsupported(), None);
        let end = |n: u64| Tick((n * 123450 * 32 * 3 * 8192).div_ceil(256 * (200 * 8192 + 1235)));
        for n in 1..=200 {
            w(&mut b, L + 40, n);
            assert_eq!(b.next_event(), Some(end(n.into())));
            b.sync(end(n.into()));
        }
        b.sync(end(201));
        for (i, f) in b.usart_mut(Lpuart1).take_tx().iter().enumerate() {
            assert_eq!(f.end, end(i as u64 + 2));
        }
    }
}

#[test]
fn alternate_functions() {
    use essiun_stm32h743::gpio::PortId;
    let mut b = bus();
    w(&mut b, R + 0xe0, 3);
    for (port, tx, af) in [(PortId::A, 9, 3), (PortId::B, 6, 8)] {
        let base = port.base();
        w(&mut b, base, 10 << (2 * tx));
        assert!(!b.lpuart1_routed(port, tx));
        w(
            &mut b,
            base + 32 + 4 * (tx as u32 / 8),
            (af * 17) << (4 * (tx % 8)),
        );
        assert!(b.lpuart1_routed(port, tx));
        assert!(b.lpuart1_routed(port, tx + 1));
        assert!(!b.lpuart1_routed(port, tx - 1));
    }
}
