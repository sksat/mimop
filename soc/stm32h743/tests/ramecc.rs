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

// RM0433 §§12.3.6, 37.3.15, 38.4.5. AXISRAML selects only AXI double errors.
#[test]
fn axi_double_error_holds_system_break_until_monitor_clear() {
    let mut b = bus();
    let tim = 0x4001_0000;
    let h = 0x4001_7400;
    let cfg = 0x5800_0418;
    for (a, v) in [
        (R + 0xf4, 2),
        (R + 0xf0, 1 | (1 << 29)),
        (cfg, 1 << 15),
        (cfg, 0),
        (tim + 0x44, 0x8000),
        (tim + 12, 128),
        (h + 0x390, 32),
        (h + 0xe4, 32),
        (h + 0xbc, 1),
        (h + 0x394, 1),
    ] {
        w(&mut b, a, v);
    }
    assert_eq!(r(&mut b, cfg), 1 << 15);
    assert!(b.report_ram_error(0x24000000, RamError::Single));
    assert!(b.report_ram_error(0x38000000, RamError::Double));
    assert_eq!(r(&mut b, tim + 0x44), 0x8000);
    assert_ne!(r(&mut b, h + 0x84) & (1 << 18), 0);
    assert!(b.report_ram_error(0x24000000, RamError::Double));
    assert_eq!(r(&mut b, tim + 0x44), 0);
    assert_eq!(r(&mut b, h + 0x84) & (1 << 18), 0);
    assert_eq!(r(&mut b, h + 0x388), 32);
    assert!(b.irq_line(109));
    assert!(b.irq_line(24));
    w(&mut b, tim + 16, 0);
    w(&mut b, tim + 0x44, 0x8000);
    assert_eq!(r(&mut b, tim + 16), 1 << 13);
    assert_eq!(r(&mut b, tim + 0x44), 0);
    w(&mut b, D1 + 0x24, 0);
    w(&mut b, tim + 16, 0);
    w(&mut b, tim + 0x44, 0x8000);
    w(&mut b, h + 0x38c, 32);
    assert_eq!(r(&mut b, tim + 0x44), 0x8000);
    assert!(!b.irq_line(24));
    assert!(!b.irq_line(109));
}

// RM0433 §12.3.6. CM7L also applies when HardFault itself faults.
#[test]
fn lockup_break_bypasses_bke() {
    let mut s = program(&[0xde00]);
    s.bus_mut().load_flash(0x200, &0xde00u16.to_le_bytes());
    for (a, v) in [
        (R + 0xf4, 2),
        (R + 0xf0, 1),
        (0x58000418, 64 | (1 << 15)),
        (0x40010044, 0x8000),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(mimop::time::Tick(20));
    assert!(
        s.halt_reason().is_some_and(|r| r.starts_with("lockup:")),
        "{:?}",
        s.halt_reason()
    );
    assert_eq!(s.cpu_read32(0x40010044), Ok(0));
    // Clearing an ECC flag must not release the lockup break.
    assert!(s.bus_mut().report_ram_error(0x24000000, RamError::Double));
    for (a, v) in [(D1 + 0x24, 0), (0x40010010, 0), (0x40010044, 0x8000)] {
        s.cpu_write32(a, v).unwrap();
    }
    assert_eq!(s.cpu_read32(0x40010044), Ok(0));
}

// RM0433 §§6.8.1 and 12.3.6. PVDL protects PVDE and PLS independently of DBP.
#[test]
fn pvd_break_lock() {
    let mut b = bus();
    let pwr = 0x5802_4800;
    let cfg = 0x5800_0418;
    for (a, v) in [(R + 0xf4, 2), (pwr, 0xf0), (cfg, 4), (cfg, 0), (pwr, 256)] {
        w(&mut b, a, v);
    }
    assert_eq!(r(&mut b, pwr) & 0x1f0, 0x1f0);
}
