use mimop_stm32_common::ip::rtc_v2::{F411, F446, H7, L476, Rtc};

fn init(tr: u32, dr: u32, prer: u32, cr: u32) -> Rtc {
    let mut r = Rtc::default();
    for (o, v) in [(36, 202), (36, 83), (12, 128)] {
        r.write(H7, o, v).unwrap();
    }
    r.advance(2);
    assert_eq!(r.read(12) & 0xc3, 0xc0);
    for (o, v) in [(8, cr | 32), (0, tr), (4, dr), (16, prer), (12, 0)] {
        r.write(H7, o, v).unwrap();
    }
    r.advance(4);
    assert_eq!(r.read(12) & 3, 3);
    r
}

// RM0433 §§46.3.5, 46.6.3, 46.6.11.
#[test]
fn daylight_and_subsecond_shift() {
    let mut r = init(0x515959, 0x99f231, 7, 64);
    r.advance(8);
    assert_eq!(r.read(0), 0x120000);
    assert_eq!(r.read(4), 0x2101);
    for (hours, tr) in [(2, 0x120000), (1, 0x10000), (2, 0x120000)] {
        r.write(H7, 8, 0x40060 | hours << 16).unwrap();
        assert_eq!(r.read(0), tr);
        assert_eq!(r.read(8), 0x40060);
    }
    r.write(H7, 44, 0x80000003).unwrap();
    assert_ne!(r.read(12) & 8, 0);
    r.advance(1);
    assert_eq!(r.read(12) & 40, 0);
    assert_eq!(r.read(40), 9);
    assert_eq!(r.read(0), 0x120001);
    r.advance(10);
    assert_eq!(r.read(0), 0x120002);
}

// RM0433 §46.3.13. Exercise both pulse directions and shortened windows.
#[test]
fn calibration_and_sparse_alarm() {
    for (cal, expected) in [(0, 0), (0x8000, -527), (0x4003, 0), (0x100, 264)] {
        let mut r = init(0, 0x242101, 0x7f00ff, 0);
        r.write(H7, 60, cal).unwrap();
        r.write(H7, 28, 0x80000033).unwrap();
        r.write(H7, 8, 0x1120).unwrap();
        r.advance(384);
        assert_eq!(r.read(12) & 65536, 0);
        let n = r.next_cycles(true).unwrap();
        assert!(n > 1_000_000);
        let mut split = r.clone();
        r.advance(n);
        split.advance(n - 1);
        assert_eq!(split.interrupts(), [false; 3]);
        split.advance(1);
        assert_eq!(r, split);
        assert_eq!(r.interrupts(), [true, false, false]);
        assert_eq!(r.next_cycles(true), None);
        assert_eq!(n as i64, 33 * 32768 - 384 + expected);
    }
}

#[test]
fn capabilities_and_write_keys() {
    for caps in [H7, L476, F411, F446] {
        let n = if caps.extended_tamper { 32 } else { 20 };
        assert!(caps.implemented(0x50 + 4 * (n - 1)));
        assert!(!caps.implemented(0x50 + 4 * n));
    }
    let mut r = Rtc::default();
    for (o, v) in [(36, 202), (36, 82), (8, 32), (76, 3), (64, 1), (80, 123)] {
        r.write(H7, o, v).unwrap();
    }
    assert_eq!(r.read(8), 0);
    assert_eq!(r.read(76), 3);
    assert_eq!(r.read(64), 1);
    assert_eq!(r.read(80), 123);
}

// RM0433 §§46.3.6–7, 46.6.6–8. Monday to Wednesday crosses a leap day.
#[test]
fn weekday_and_extended_wakeup() {
    use mimop_stm32_common::ip::rtc_v2::{ALRMBR, CR, DR, ISR, WUTR};
    let mut r = init(0x235958, 0x242228, 3, 0);
    r.write(H7, ALRMBR, 0x43000000).unwrap();
    r.write(H7, WUTR, 1).unwrap();
    r.write(H7, CR, 0x6626).unwrap();
    r.write(H7, WUTR, 5).unwrap();
    assert_eq!(r.read(WUTR), 1);
    assert_eq!(r.next_cycles(true), Some(65538 * 4));
    r.advance(65538 * 4);
    assert_eq!(r.interrupts(), [false, false, true]);
    assert_eq!(r.read(DR), 0x244229);
    assert_eq!(r.next_cycles(true), Some((86402 - 65538) * 4));
    r.advance((86402 - 65538) * 4);
    assert_eq!(r.read(DR), 0x246301);
    assert_eq!(r.read(ISR) & 0x700, 0x600);
}

// RM0433 §46.3.8. The shadow registers are synchronized again after wakeup from Stop.
#[test]
fn shadow_sync_waits_for_its_clock() {
    let mut r = init(0, 0x202101, 0x7f_00ff, 0);
    r.write(H7, 8, 0).unwrap();
    r.advance(10);
    assert_ne!(r.read(12) & 32, 0);
    r.write(H7, 12, 0).unwrap();
    assert_eq!(r.next_cycles(true), Some(2));
    r.advance_clock(5 * 32768, false);
    assert_eq!(r.read(12) & 32, 0);
    assert_eq!(r.next_cycles(false), None);
    assert_eq!(r.next_cycles(true), Some(2));
    r.advance(2);
    assert_ne!(r.read(12) & 32, 0);
    assert_eq!(r.read(0), 5);
}
