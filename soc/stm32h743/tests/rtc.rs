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
        for (o, v) in [(8, 3), (12, 0), (20, seed % 4), (8, 0x4403)] {
            step.cpu_write32(T + o, v).unwrap();
        }
        run.restore_state(&step.save_state().unwrap()).unwrap();
        let end = Tick(step.current_tick().0 + u64::from(seed >> 16) % 22000);
        while step.current_tick() < end {
            assert!(step.step_one());
        }
        if i % 2 == 0 {
            run.run_until(end);
        } else {
            run.run_until_clock_change(end);
        }
        assert!(
            step.save_state().unwrap() == run.save_state().unwrap(),
            "{i}"
        );
    }
}

#[test]
#[ignore = "build with sh soc/stm32h743/tests/rtc-hal/build.sh /tmp/rtc.elf"]
fn hal_stop_alarm_reset() {
    let mut s = program(&[0xe7fe]);
    s.load_elf(
        &std::fs::read(std::env::var("RTC_ELF").unwrap_or_else(|_| "/tmp/rtc.elf".into())).unwrap(),
    )
    .unwrap();
    s.run_until(Tick(65_000_000));
    assert_eq!(s.halt_reason(), None);
    assert_eq!(s.cpu_read32(T + 80), Ok(0x743));
    assert_eq!(s.cpu_read32(T + 84), Ok(0x120001));
}
