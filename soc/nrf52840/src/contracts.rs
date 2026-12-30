use crate::bus::Bus;
use mimop_core::{bus::BusAccessor, time::Tick};
use mimop_stm32_mainline::bus::{MainlineBus, PollBus};
const TIMER: u32 = 0x40008000;
const PPI: u32 = 0x4001f000;
const RTC: u32 = 0x4000b000;
#[test]
fn clear_before_ppi_capture_and_fork() {
    let mut b = Bus::default();
    for (a, v) in [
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
