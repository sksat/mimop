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
