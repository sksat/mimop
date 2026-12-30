mod common;
use common::*;
use mimop_stm32h743::bus::RamError;
const D1: u32 = 0x52009000;
const D2: u32 = 0x48023000;
const D3: u32 = 0x58027000;

#[test]
fn monitor_banks_and_reserved_words() {
    let mut b = bus();
    for (base, n) in [(D1, 5), (D2, 5), (D3, 2)] {
        assert_eq!(r(&mut b, base), 0);
        w(&mut b, base, !0);
        assert_eq!(r(&mut b, base), 15);
        for i in 1..=n {
            let cr = base + 32 * i;
            for j in (0..=20).step_by(4) {
                if j == 16 && (base != D1 || i > 2) {
                    assert!(b.read32(&(), cr + j).is_err());
                    assert!(b.write32(&(), cr + j, 0).is_err());
                    continue;
                }
                assert_eq!(r(&mut b, cr + j), 0);
                w(&mut b, cr + j, !0);
                assert_eq!(r(&mut b, cr + j), if j == 0 { 60 } else { 0 });
            }
            assert!(b.read32(&(), cr + 24).is_err());
        }
        assert!(b.read32(&(), base + 32 * (n + 1)).is_err());
    }
    assert!(!b.irq_line(145));
}

#[test]
fn log_and_interrupt_enables_are_independent() {
    let mut b = bus();
    assert!(!b.report_ram_error(0x08000000, RamError::Single));
    for (addr, cr, index) in [
        (0x24000018, D1 + 32, 3),
        (0x20000014, D1 + 128, 2),
        (0x30030014, D2 + 128, 5),
        (0x38000018, D3 + 32, 6),
    ] {
        w(&mut b, addr, 123);
        w(&mut b, cr, 32);
        assert!(b.report_ram_error(addr, RamError::Single));
        assert_eq!(r(&mut b, cr + 8), index);
        assert_eq!(r(&mut b, cr + 12), 123);
        assert!(!b.irq_line(145));
        w(&mut b, cr, 4);
        assert!(b.irq_line(145));
        b.report_ram_error(addr, RamError::Double);
        w(&mut b, cr + 4, 2);
        assert_eq!(r(&mut b, cr + 4), 2);
        assert!(!b.irq_line(145));
        let base = cr & !1023;
        w(&mut b, base, 4);
        assert!(!b.irq_line(145));
        w(&mut b, base, 1);
        assert!(!b.irq_line(145));
        w(&mut b, base, 5);
        assert!(b.irq_line(145));
        w(&mut b, cr + 4, 0);
        assert!(!b.irq_line(145));
        w(&mut b, base, 0);
    }
}
