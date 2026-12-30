mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::{
    gpio::PortId,
    memory_map::{BACKUP_SRAM_BASE, EXTI_BASE as E},
};
const T: u32 = 0x58004000;
const C: u64 = 2000;

fn setup(b: &mut Bus) {
    for (a, v) in [
        (P, 256),
        (R + 0xf4, 65536),
        (R + 0x74, 1),
        (R + 0x70, 0x8200),
        (T + 36, 202),
        (T + 36, 83),
    ] {
        w(b, a, v);
    }
}

// RM0433 §§46.3.8–9, 46.6.4 RTC calendar initialization, reading the calendar, RTC_ISR and RTC_WPR.
#[test]
fn leap_shadow_and_protection() {
    let mut b = bus();
    setup(&mut b);
    w(&mut b, T + 12, 128);
    b.sync(Tick(2 * C));
    assert_eq!(r(&mut b, T + 12) & 192, 192);
    w(&mut b, T + 16, 7);
    w(&mut b, T, 0x235959);
    w(&mut b, T + 4, 0x246228);
    w(&mut b, T + 12, 0);
    w(&mut b, T + 36, 255);
    w(&mut b, T + 8, 32);
    assert_eq!(r(&mut b, T + 8), 0);
    b.sync(Tick(4 * C));
    assert_ne!(r(&mut b, T + 12) & 32, 0);
    assert_eq!(r(&mut b, T), 0x235959);
    b.sync(Tick(14 * C));
    assert_eq!(r(&mut b, T + 4), 0x246228);
    assert_eq!(r(&mut b, T), 0);
    assert_eq!(r(&mut b, T + 4), 0x248229);
    w(&mut b, T + 12, 0);
    assert_ne!(r(&mut b, T + 12) & 32, 0);
    w(&mut b, T + 36, 202);
    w(&mut b, T + 36, 83);
    w(&mut b, T + 12, 0);
    assert_eq!(r(&mut b, T + 12) & 32, 0);
}

// RM0433 §§46.3.6–7, 46.6.17–18 RTC alarm subsecond registers, periodic wakeup, §20 EXTI pending register.
#[test]
fn alarms_and_wakeup() {
    let mut b = bus();
    setup(&mut b);
    w(&mut b, E, 0xe0000);
    w(&mut b, E + 128, 0xe0000);
    for (o, v) in [
        (28, 0x80808080),
        (32, 0x80808080),
        (68, 0xf0000fe),
        (72, 0xf0000fd),
        (20, 2),
        (8, 0x7723),
    ] {
        w(&mut b, T + o, v);
    }
    assert_eq!(b.next_event(), Some(Tick(6 * C)));
    b.sync(Tick(6 * C));
    assert_eq!(r(&mut b, E + 136), 1 << 19);
    b.sync(Tick(128 * C));
    assert_eq!(r(&mut b, T + 12) & 0x700, 0x500);
    b.sync(Tick(256 * C));
    assert_eq!(r(&mut b, T + 12) & 0x700, 0x700);
    assert_eq!(r(&mut b, E + 136), 0xa0000);
    w(&mut b, T + 12, 0x200);
    assert_eq!(r(&mut b, T + 12) & 0x700, 0x700);
    b.sync(Tick(256 * C + 2));
    assert_eq!(r(&mut b, T + 12) & 0x700, 0x200);
}

// RM0433 §§46.3.1, 46.3.14–15 RTC tamper detection and timestamp, backup SRAM.
#[test]
fn tamper_capture() {
    let mut b = bus();
    setup(&mut b);
    w(&mut b, T + 36, 255);
    w(&mut b, T + 64, 0x85);
    w(&mut b, T + 80, 123);
    w(&mut b, BACKUP_SRAM_BASE, 456);
    b.gpio_mut(PortId::C).set_external(13, Some(true));
    b.sync(Tick(384 * C));
    assert_eq!(r(&mut b, T + 12) & 0x2800, 0x2800);
    assert_eq!(r(&mut b, T + 52), 0x2101);
    assert_eq!(r(&mut b, T + 80), 0);
    assert_eq!(r(&mut b, BACKUP_SRAM_BASE), 0);
    // RM0433 §8.4.6. Resetting RTC registers cannot bypass SRAM protection.
    w(&mut b, R + 0x70, 1 << 16);
    w(&mut b, R + 0x70, 0);
    w(&mut b, BACKUP_SRAM_BASE, 789);
    assert_eq!(r(&mut b, BACKUP_SRAM_BASE), 0);
    w(&mut b, BACKUP_SRAM_BASE, 0);
    w(&mut b, BACKUP_SRAM_BASE, 789);
    assert_eq!(r(&mut b, BACKUP_SRAM_BASE), 789);
}

#[test]
fn batch_and_restore() {
    let mut step = program(&[0xe7fe]);
    setup(step.bus_mut());
    let mut run = program(&[0xe7fe]);
    let mut seed = 42u32;
    for i in 0..24 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        step.cpu_write32(T + 8, 3).unwrap();
        step.cpu_write32(T + 12, 0).unwrap();
        while step.cpu_read32(T + 12).unwrap() & 4 == 0 {
            assert!(step.step_one());
        }
        step.cpu_write32(T + 20, seed % 4).unwrap();
        step.cpu_write32(T + 8, 0x4423).unwrap();
        let offset = u64::from(seed >> 8) % 3500;
        for _ in 0..offset {
            assert!(step.step_one());
        }
        if i % 6 == 0 {
            run.restore_state(&step.save_state().unwrap()).unwrap();
        } else {
            run = step.fork().unwrap();
        }
        assert_eq!(step.bus().next_event(), run.bus().next_event());
        let end = Tick(step.current_tick().0 + u64::from(seed >> 16) % 22000);
        while step.current_tick() < end {
            assert!(step.step_one());
        }
        if i % 2 == 0 {
            run.run_until(end);
        } else {
            run.run_until_clock_change(end);
        }
        assert_eq!(step.current_tick(), run.current_tick());
        assert_eq!(step.executed_instructions(), run.executed_instructions());
        for o in [12, 40, 0, 4] {
            assert_eq!(step.cpu_read32(T + o), run.cpu_read32(T + o), "{i}");
        }
        if i % 6 == 0 {
            assert!(
                step.save_state().unwrap() == run.save_state().unwrap(),
                "{i}"
            );
        }
    }
}

#[test]
#[ignore = "build with sh soc/stm32h743/tests/rtc-hal/build.sh /tmp/rtc.elf"]
fn hal_stop_alarm_reset() {
    use mimop_stm32h743::{Part, system::Stm32h743System};
    let elf =
        std::fs::read(std::env::var("RTC_ELF").unwrap_or_else(|_| "/tmp/rtc.elf".into())).unwrap();
    for part in [Part::H743, Part::H753] {
        let mut s = Stm32h743System::with_part(part, None);
        s.load_elf(&elf).unwrap();
        s.run_until(Tick(65_000_000));
        assert_eq!(s.halt_reason(), None);
        assert_eq!(s.cpu_read32(T + 80), Ok(0x743));
        assert_eq!(s.cpu_read32(T + 84), Ok(0x120001));
    }
}

// RM0433 §§8.7, 46.3.4. The APB gate does not stop the calendar.
#[test]
fn source_selection_and_freeze() {
    for (source, ticks) in [(0x8101, 250000), (0x8200, 256000), (0x8300, 16384)] {
        let mut b = bus().with_lse(32768);
        for (a, v) in [
            (P, 256),
            (R + 0xf4, 65536),
            (R, 0x50001),
            (R + 16, 16 << 8),
            (R + 0x70, source),
            (T + 36, 202),
            (T + 36, 83),
            (T + 8, 32),
        ] {
            w(&mut b, a, v);
        }
        assert_eq!(b.next_event(), None);
        w(&mut b, R + 0xf4, 0);
        b.sync(Tick(ticks - 1));
        w(&mut b, R + 0xf4, 65536);
        assert_eq!(r(&mut b, T + 40), 255);
        w(&mut b, R + 0x70, source & !0x8000);
        b.sync(Tick(2 * ticks - 1));
        assert_eq!(r(&mut b, T + 40), 255);
        w(&mut b, R + 0x70, source);
        b.sync(Tick(2 * ticks));
        assert_eq!(r(&mut b, T + 40), 254, "{source:x}");
    }
}

// RM0433 §§46.3.14–15, 46.6.16. PI8 is available on the larger package.
#[test]
fn tamper_filter_and_overflow() {
    let mut b = Bus::with_config(mimop_stm32h743::Config {
        part: mimop_stm32h743::Part::H753,
        package: mimop_stm32h743::Package::Tfbga240,
        hse_hz: None,
        hse_bypass: false,
        lse_hz: None,
    });
    setup(&mut b);
    w(&mut b, E, 1 << 18);
    w(&mut b, E + 128, 1 << 18);
    w(&mut b, T + 8, 0x8820);
    w(&mut b, T + 64, 0x180000 | 0xf18);
    w(&mut b, T + 204, 42);
    b.gpio_mut(PortId::I).set_external(8, Some(true));
    b.sync(Tick(300 * C));
    b.gpio_mut(PortId::I).set_external(8, Some(false));
    b.sync(Tick(512 * C));
    b.gpio_mut(PortId::I).set_external(8, Some(true));
    b.sync(Tick(1408 * C - 1));
    assert_eq!(r(&mut b, T + 12) & 0x4000, 0);
    b.sync(Tick(1408 * C));
    assert_ne!(r(&mut b, T + 12) & 0x4000, 0);
    assert_eq!(r(&mut b, T + 204), 42);
    assert_eq!(r(&mut b, E + 136), 1 << 18);
    w(&mut b, T + 64, 0x20);
    b.gpio_mut(PortId::C).set_external(1, Some(true));
    assert_ne!(r(&mut b, T + 12) & 0x8000, 0);
    assert_eq!(r(&mut b, T + 204), 0);
    for level in [true, false, true] {
        b.gpio_mut(PortId::C).set_external(13, Some(level));
    }
    assert_eq!(r(&mut b, T + 12) & 0x1800, 0x1000);
    b.sync(Tick(1664 * C));
    assert_eq!(r(&mut b, T + 12) & 0x1800, 0x1800);
    assert_eq!(r(&mut b, T + 56), 244);
}

// RM0433 §§46.4–5, table 382. Standby wake performs a system reset.
#[test]
fn standby_wakeup_and_iwdg() {
    let mut s = program(&[0xbf30, 0xe7fe]);
    setup(s.bus_mut());
    for (a, v) in [
        (0xe000ed10, 4),
        (P + 16, 7),
        (T + 80, 123),
        (T + 20, 1),
        (T + 8, 0x4423),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(5001));
    assert_eq!(
        s.snapshot().power,
        mimop_stm32h743::sleep::PowerState::Standby
    );
    let mut restored = s.fork().unwrap();
    for m in [&mut s, &mut restored] {
        m.run_until_clock_change(Tick(9000));
        assert_ne!(m.cpu_read32(P + 16).unwrap() & 0x40, 0);
        m.cpu_write32(R + 0xf4, 65536).unwrap();
        assert_ne!(m.cpu_read32(T + 12).unwrap() & 1024, 0);
        m.inject_watchdog_reset().unwrap();
        m.cpu_write32(R + 0xf4, 65536).unwrap();
        assert_eq!(m.cpu_read32(T + 80), Ok(123));
        assert_eq!(m.cpu_read32(T + 8), Ok(0x4423));
        m.run_until(Tick(128 * C));
        assert_eq!(m.cpu_read32(T + 40), Ok(254));
    }
    assert!(s.save_state().unwrap() == restored.save_state().unwrap());
}

// RM0433 §§46.3.16–17. Pad generation must not be silently accepted.
#[test]
fn unsupported_outputs() {
    let mut b = bus();
    setup(&mut b);
    for mode in [1 << 21, 1 << 23] {
        w(&mut b, T + 8, mode);
        halt(&mut b, "RTC_OUT");
    }
}
