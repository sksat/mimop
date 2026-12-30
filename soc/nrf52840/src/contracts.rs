use crate::bus::Bus;
use mimop_core::{bus::BusAccessor, time::Tick};
use mimop_cortex_m::mainline::bus::{PollBus, V7mBus};
const TIMER: u32 = 0x40008000;
const PPI: u32 = 0x4001f000;
const RTC: u32 = 0x4000b000;
#[test]
fn clear_before_ppi_capture_and_fork() {
    let mut b = Bus::default();
    for (a, v) in [
        (TIMER + 0x510, 0),
        (TIMER + 0x540, 2),
        (TIMER + 0x200, 1),
        (PPI + 0x510, TIMER + 0x140),
        (PPI + 0x514, TIMER + 0x44),
        (PPI + 0x910, TIMER + 4),
        (PPI + 0x800, 1),
        (PPI, 1),
        (TIMER, 1),
    ] {
        b.write32(&(), a, v).unwrap()
    }
    assert_eq!(b.next_event(), Some(Tick(8)));
    b.set_now(Tick(8));
    assert_eq!(b.read32(&(), TIMER + 0x140).unwrap(), 1);
    assert_eq!(b.read32(&(), TIMER + 0x544).unwrap(), 0);
    assert_eq!(b.next_event(), None);
    b.write32(&(), PPI + 4, 1).unwrap();
    assert_eq!(b.read32(&(), PPI + 0x500).unwrap(), 0);
}
#[test]
fn fixed_channel_starts_timer() {
    let mut b = Bus::default();
    for (a, v) in [
        (0x40000008, 1),
        (RTC + 0x540, 1),
        (RTC + 0x340, 1 << 16),
        (PPI + 0x500, 1 << 30),
        (TIMER + 0x510, 0),
        (TIMER + 0x540, 2),
        (RTC, 1),
    ] {
        b.write32(&(), a, v).unwrap()
    }
    b.set_now(Tick(1));
    b.set_now(Tick(1955));
    assert_eq!(b.next_event(), Some(Tick(1963)));
}
#[test]
fn counter_loop_stops() {
    let mut b = Bus::default();
    for (a, v) in [
        (TIMER + 0x504, 1),
        (TIMER + 0x540, 1),
        (TIMER + 0x200, 1),
        (PPI + 0x510, TIMER + 0x140),
        (PPI + 0x514, TIMER + 8),
        (PPI + 0x500, 1),
        (TIMER, 1),
        (TIMER + 8, 1),
    ] {
        let _ = b.write32(&(), a, v);
    }
    assert!(b.failure.unwrap().contains("TIMER0"));
}

#[test]
fn startup_registers() {
    let mut b = Bus::default();
    let dcdcen0 = 0x40000580;
    assert_eq!(b.read32(&(), dcdcen0).unwrap(), 0);
    b.write32(&(), dcdcen0, 1).unwrap();
    assert_eq!(b.read32(&(), dcdcen0).unwrap(), 1);
    assert!(b.read32(&(), 0x4000057c).is_err());
    assert_eq!(b.read32(&(), TIMER + 0x510).unwrap(), 4);
    assert_eq!(b.read32(&(), 0x50000a3c).unwrap(), 2);
    assert!(b.write32(&(), 0x50000a40, 1).is_err());
    b.write32(&(), 0x50000808, 1 << 15).unwrap();
    b.write32(&(), 0x50000818, 1 << 15).unwrap();
    assert_eq!(b.outputs(), (1 << 47, 1 << 47));
    let protect = 0x10001208;
    assert!(b.write32(&(), protect, 0x5a).is_err());
    b.write32(&(), 0x4001e504, 1).unwrap();
    b.write32(&(), protect, 0x5a).unwrap();
    b.reset();
    assert_eq!(b.read32(&(), protect).unwrap(), 0x5a);
    assert_eq!(b.read32(&(), 0x4001e504).unwrap(), 0);
}
#[test]
fn lfclk_sources_and_irq() {
    use mimop_cortex_m::mainline::nvic::Nvic;
    for source in 0..=2 {
        let mut b = Bus::default();
        let mut nvic = Nvic::new();
        let clock = 0x40000000;
        b.write32(&(), clock + 0x518, source).unwrap();
        b.write32(&(), clock + 8, 1).unwrap();
        assert_eq!(b.read32(&(), clock + 0x104).unwrap(), 0);
        b.set_now(Tick(1));
        assert_eq!(b.read32(&(), clock + 0x418).unwrap(), source | 1 << 16);
        b.write32(&(), clock + 0x304, 2).unwrap();
        b.sample(&mut nvic);
        assert!(nvic.line_level(0));
        b.write32(&(), clock + 0x104, 0).unwrap();
        b.sample(&mut nvic);
        assert!(!nvic.line_level(0));
    }
}
#[test]
fn timer_prescaler_and_wrap() {
    let mut b = Bus::default();
    b.write32(&(), TIMER + 0x508, 1).unwrap();
    b.write32(&(), TIMER + 0x540, 1).unwrap();
    b.write32(&(), TIMER, 1).unwrap();
    assert_eq!(b.next_event(), Some(Tick(64)));
    b.set_now(Tick(63));
    assert_eq!(b.next_event(), Some(Tick(64)));
    b.set_now(Tick(64));
    assert_eq!(b.next_event(), Some(Tick(256 * 64)));
}
#[test]
fn strict_endpoints_and_shared_modes() {
    let mut b = Bus::default();
    assert!(b.write32(&(), PPI + 0x514, TIMER + 0x540).is_err());
    assert!(b.failure.take().unwrap().contains("TIMER0"));
    for (mode, name) in [(6, "TWIM"), (7, "SPIM")] {
        assert!(b.write32(&(), 0x40003500, mode).is_err());
        assert!(b.failure.take().unwrap().contains(name));
    }
}
