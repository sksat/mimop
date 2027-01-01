//! RM0351 §§24.4.8, 24.8.1, 24.8.6 and RM0433 §§30.4, 30.8.
use mimop_stm32_common::ip::dfsdm::Dfsdm;
fn configured(order: u32, ratio: u32, iosr: u32) -> Dfsdm {
    let mut d = Dfsdm::default();
    for (o, v) in [
        (0, 0x80002080),
        (0x114, order << 29 | (ratio - 1) << 16 | (iosr - 1)),
        (0x104, 2),
        (0x100, 0x20060001),
    ] {
        d.write(o, v, !0, false).unwrap();
    }
    d
}
#[test]
fn impulse_response_matches_repeated_moving_sums() {
    for order in 0..=5 {
        let mut d = configured(order, 3, 2);
        let mut data: Vec<i64> = (0..100).map(|i| i * 13 % 21 - 10).collect();
        let inputs = data.clone();
        for _ in 0..if order == 0 { 2 } else { order } {
            data = (0..100)
                .map(|i: usize| data[i.saturating_sub(2)..=i].iter().sum())
                .collect();
        }
        if order == 0 {
            for i in (6..100).rev() {
                data[i] += data[i - 6];
            }
        }
        let first = if order == 0 {
            17
        } else {
            3 * (order + 1) + order
        };
        for (i, s) in inputs.into_iter().enumerate() {
            d.parallel(0, s as i16);
            let n = i as u32 + 1;
            let ready = n >= first && (n - first).is_multiple_of(6);
            assert_eq!(d.irq(0), ready, "order {order} sample {n}");
            if ready {
                let value = d.read(0x11c) as i32 >> 8;
                assert_eq!(
                    i64::from(value),
                    data[i] + data[i - 3],
                    "order {order} sample {n}"
                );
                assert!(!d.irq(0));
            }
        }
    }
}

#[test]
fn serial_short_circuit_and_injected_watchdog() {
    let mut d = Dfsdm::default();
    for (o, v) in [
        (0, 0x800000a0),
        (8, 3),
        (0x104, 1 << 16 | 0x31),
        (0x114, 2),
        (0x120, 1 << 8),
        (0x100, 3),
    ] {
        d.write(o, v, !0, false).unwrap();
    }
    for _ in 0..3 {
        d.serial(0, true);
    }
    assert_eq!(d.read(0x118), 3 << 8);
    assert_eq!(d.read(0x128), 1 << 8);
    assert_eq!(d.read(0x108) & 0xff000010, 0x1000010);
    d.write(0x10c, 1 << 24, !0, false).unwrap();
    d.write(0x12c, 256, !0, false).unwrap();
    assert!(!d.irq(0));
}

// RM0351 §24.8.1 and RM0433 §30.8.1. JSCAN controls how many channels a start consumes.
#[test]
fn injected_group_wraps_after_the_highest_selected_channel() {
    for scan in [0, 16] {
        let mut d = Dfsdm::default();
        for (off, value) in [(0, 0x80002080), (64, 0x2080), (0x110, 5)] {
            d.write(off, value, !0, false).unwrap();
        }
        for ch in [0, 2, 0, 2] {
            if ch == 0 || scan == 0 {
                d.write(0x100, 3 | scan, !0, false).unwrap();
            }
            d.parallel(2 - ch, 42);
            assert_eq!(d.read(0x108) & 1, 0);
            d.parallel(ch, 9);
            assert_eq!(d.read(0x108) & 1, 1);
            assert_eq!(d.read(0x118), 9 << 8 | ch as u32);
            assert_eq!(d.read(0x108) & (1 << 13) != 0, scan != 0 && ch == 0);
        }
    }
}

// RM0351 §24.4, Figures 166–168, RM0433 §30.4. CKABF stays set until synchronization.
#[test]
fn spi_clock_watch_and_opposite_polarities() {
    use mimop::time::Tick;
    let mut d = Dfsdm::default();
    for (off, v) in [
        (0, 0x800300c0),
        (0x104, 64),
        (0x100, 0x20060001),
        (0x10c, 0xff0000),
    ] {
        d.write(off, v, !0, false).unwrap();
    }
    assert_eq!(d.read(0x108) >> 16, 255);
    d.pins(0, false, true, Tick(0), 1);
    d.pins(0, true, true, Tick(2), 1);
    assert_eq!(d.read(0x11c), 256);
    d.pins(0, false, false, Tick(4), 1);
    assert_eq!(d.read(0x108) & 2, 0);
    d.write(0x10c, 0xff0000, !0, false).unwrap();
    assert!(!d.irq(0));
    assert_eq!(d.deadline(), Some(Tick(36)));
    d.sync(Tick(35));
    assert!(!d.irq(0));
    d.sync(Tick(36));
    assert!(d.irq(0));
    assert_eq!(d.deadline(), None);
    d.write(0x10c, 1 << 16, !0, false).unwrap();
    assert!(d.irq(0));
    d.write(0, 0x80030000, !0, false).unwrap();
    d.write(0, 0x80030081, !0, false).unwrap();
    d.pins(0, true, true, Tick(40), 1);
    d.pins(0, false, false, Tick(41), 1);
    assert_eq!(d.read(0x11c) as i32, -256);
}

// RM0351 §24.4, Figures 167–168. A half-period boundary does not represent a second bit.
#[test]
fn manchester_recovery_and_missing_transition() {
    use mimop::time::Tick;
    for polarity in [0, 1] {
        let mut d = Dfsdm::default();
        d.write(0, 0x800600c2 | polarity, !0, false).unwrap();
        d.write(0x100, 0x20060001, !0, false).unwrap();
        for (tick, level) in [(0, false), (1, true), (11, false)] {
            d.pins(0, false, level, Tick(tick), 1);
        }
        let expected = if polarity == 0 { 256 } else { -256 };
        assert_eq!(d.read(0x11c) as i32, expected);
        d.pins(0, false, true, Tick(16), 1);
        assert_eq!(d.read(0x108) & 2, 0);
        d.pins(0, false, false, Tick(21), 1);
        assert_eq!(d.read(0x11c) as i32, expected);
        assert_eq!(d.deadline(), Some(Tick(35)));
        d.sync(Tick(35));
        d.write(0x10c, 1 << 16, !0, false).unwrap();
        assert_ne!(d.read(0x108) & 65536, 0);
    }
}

// RM0351 §24.7.1 and RM0433 §30.7.1. SPICKSEL=2 samples every second falling edge.
#[test]
fn divided_internal_clock_pauses_with_gate() {
    use mimop::time::Tick;
    let mut d = Dfsdm::default();
    d.write(0, 0x80030088, !0, false).unwrap();
    d.write(0x100, 0x20060001, !0, false).unwrap();
    d.pins(0, false, true, Tick(0), 1);
    assert_eq!(d.deadline(), Some(Tick(6)));
    d.sync(Tick(6));
    assert_eq!(d.read(0x11c), 256);
    d.gate(false, Tick(7));
    d.gate(true, Tick(12));
    d.pins(0, false, false, Tick(18), 1);
    assert_eq!(d.deadline(), Some(Tick(19)));
    d.sync(Tick(19));
    assert_eq!(d.read(0x11c) as i32, -256);
    d.write(0, 0, !0, false).unwrap();
    assert_eq!(d.deadline(), None);
}

// RM0351 §§24.4.16–17 and RM0433 §§30.4.16–17, FLTxCR1.RCH.
#[test]
fn regular_channel_latches_until_completion_and_stop_discards_history() {
    let mut d = configured(0, 1, 2);
    d.write(32, 0x2080, !0, false).unwrap();
    d.parallel(0, 2);
    d.write(0x100, 0x21040001, !0, false).unwrap();
    d.parallel(1, 100);
    assert!(!d.irq(0));
    d.parallel(0, 3);
    assert_eq!(d.read(0x11c), 5 << 8);
    d.parallel(1, 4);
    d.parallel(1, 5);
    assert_eq!(d.read(0x11c), 9 << 8 | 1);
    d.parallel(1, 6);
    d.write(0x100, 0x21000001, !0, false).unwrap();
    assert_eq!(d.read(0x108) & (1 << 14), 0);
    d.parallel(1, 7);
    assert!(!d.irq(0));
}

// RM0351 §24.4.17 and RM0433 §30.4.17, FLTxRDATAR.RPEND.
#[test]
fn interrupted_regular_restarts_once_on_selected_channel() {
    for start_during_injection in [false, true] {
        let mut d = configured(0, 1, 2);
        d.write(32, 0x2080, !0, false).unwrap();
        if start_during_injection {
            d.write(0x100, 0, !0, false).unwrap();
        }
        d.parallel(0, 100);
        d.write(0x100, 0x20040003, !0, false).unwrap();
        d.parallel(0, 1);
        d.write(0x100, 0x21060001, !0, false).unwrap();
        let data = postcard::to_allocvec(&d).unwrap();
        let mut d: Dfsdm = postcard::from_bytes(&data).unwrap();
        d.parallel(0, 2);
        assert_eq!(d.read(0x118), 3 << 8);
        d.parallel(1, 3);
        assert!(!d.irq(0));
        d.parallel(1, 4);
        assert_eq!(d.read(0x11c), 7 << 8 | 0x11);
        d.parallel(1, 5);
        d.parallel(1, 6);
        assert_eq!(d.read(0x11c), 11 << 8 | 1);
    }
}
