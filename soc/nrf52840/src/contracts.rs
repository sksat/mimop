use crate::bus::Bus;
use mimop::{bus::BusAccessor, time::Tick};
use mimop_cortex_m::v7m::bus::{PollBus, V7mBus};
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
    use mimop_cortex_m::v7m::nvic::Nvic;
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
    for (mode, name) in [(9, "TWIS"), (2, "SPIS")] {
        assert!(b.write32(&(), 0x40003500, mode).is_err());
        assert!(b.failure.take().unwrap().contains(name));
    }
}

const ADC: u32 = 0x40007000;
const PWM: u32 = 0x4001c000;
const WDT: u32 = 0x40010000;
const RNG: u32 = 0x4000d000;
const TEMP: u32 = 0x4000c000;
const NVMC: u32 = 0x4001e000;
fn writes(b: &mut Bus, base: u32, values: &[(u32, u32)]) {
    for &(o, v) in values {
        b.write32(&(), base + o, v).unwrap();
    }
}
fn next(b: &mut Bus) {
    b.set_now(b.next_event().unwrap());
}
#[test]
fn flash_loader() {
    let mut b = Bus::default();
    assert!(b.write32(&(), 4096, 0).is_err());
    for v in [0xff0, 0xf0f] {
        writes(&mut b, NVMC, &[(0x504, 1)]);
        b.write32(&(), 4096, v).unwrap();
        assert_eq!(b.read32(&(), NVMC + 0x400).unwrap(), 0);
        next(&mut b);
    }
    assert_eq!(b.peek(4096, 4), Some(0xf00));
    writes(&mut b, NVMC, &[(0x504, 2), (0x508, 4096)]);
    next(&mut b);
    assert_eq!(b.peek(4096, 4), Some(!0));
}
#[test]
fn scan_limits() {
    let mut b = Bus::default();
    writes(
        &mut b,
        ADC,
        &[
            (0x500, 1),
            (0x510, 9),
            (0x51c, 900 << 16),
            (0x520, 1),
            (0x62c, 0x20000000),
            (0x630, 2),
            (0, 1),
        ],
    );
    next(&mut b);
    writes(&mut b, ADC, &[(4, 1)]);
    while b.next_event().is_some() {
        next(&mut b)
    }
    assert_eq!(b.peek(0x20000000, 4), Some(938));
    for o in [0x104, 0x118] {
        assert_eq!(b.read32(&(), ADC + o).unwrap(), 1);
    }
    assert_eq!(b.read32(&(), ADC + 0x634).unwrap(), 2);
}
#[test]
fn pwm_pin_and_stop() {
    for base in [PWM, 0x40021000, 0x40022000, 0x4002d000] {
        let mut b = Bus::default();
        b.write32(&(), 0x20000000, 0x8005).unwrap();
        writes(
            &mut b,
            base,
            &[
                (0x560, 13),
                (0x508, 10),
                (0x520, 0x20000000),
                (0x524, 1),
                (0x500, 1),
                (0x200, 1),
                (8, 1),
            ],
        );
        assert_ne!(b.pads & 8192, 0);
        b.set_now(Tick(20));
        assert_eq!(b.pads & 8192, 0);
        b.set_now(Tick(40));
        assert_eq!(b.read32(&(), base + 0x104).unwrap(), 1);
        assert_eq!(b.next_event(), None);
    }
}
#[test]
fn watchdog_requests() {
    let mut b = Bus::default();
    writes(
        &mut b,
        WDT,
        &[(0x504, 31), (0x508, 3), (0, 1), (0x600, 0x6e524635)],
    );
    assert_eq!(b.read32(&(), WDT + 0x404).unwrap(), 2);
    b.set_now(Tick(100));
    writes(&mut b, WDT, &[(0x604, 0x6e524635)]);
    assert_eq!(b.next_event(), Some(Tick(62600)));
    next(&mut b);
    assert_eq!(b.read32(&(), WDT + 0x100).unwrap(), 1);
}
#[test]
fn entropy_starts_temperature() {
    let mut b = Bus::default();
    let mut nvic = mimop_cortex_m::v7m::nvic::Nvic::new();
    writes(
        &mut b,
        PPI,
        &[(0x510, RNG + 0x100), (0x514, TEMP), (0x500, 1)],
    );
    writes(&mut b, TEMP, &[(0x304, 1)]);
    writes(&mut b, RNG, &[(0x200, 1), (0x304, 1), (0, 1)]);
    next(&mut b);
    b.sample(&mut nvic);
    assert!(nvic.line_level(13));
    assert!(!nvic.line_level(12));
    next(&mut b);
    b.sample(&mut nvic);
    assert!(nvic.line_level(12));
    assert_eq!(b.read32(&(), TEMP + 0x508).unwrap(), 100);
    assert_eq!(b.next_event(), None);
}
