use mimop_core::time::Tick;
use mimop_stm32h743::adc::{Block::*, *};
const C: Clocks = Clocks {
    bus: true,
    kernel: Some((1, 1)),
    sclk: Some((1, 1)),
};
const P: u32 = 1 << 28;
const Q: u32 = 1 << 31;
const L: u32 = 0xfc00000;
fn cold() -> Adc {
    let mut a = Adc::default();
    a.set_cpu_hz(10_000_000, Tick(0));
    for b in [Adc12, Adc3] {
        a.set_clocks(b, C, Tick(0));
    }
    a
}
fn w(a: &mut Adc, o: u32, v: u32, t: u64) {
    assert_eq!(a.write(Adc12, o, v, !0, Tick(t)), Ok(None), "offset {o:x}")
}
fn r(a: &mut Adc, o: u32, t: u64) -> u32 {
    a.read(Adc12, o, Tick(t)).unwrap()
}
fn powered() -> Adc {
    let mut a = cold();
    w(&mut a, 8, P, 0);
    a.sync(Tick(100));
    a
}
fn ready() -> Adc {
    let mut a = powered();
    w(&mut a, 8, P | 1, 100);
    a.sync(Tick(120));
    a
}
#[test]
fn register_reset() {
    let mut a = cold();
    for (b, base) in [(Adc12, 0), (Adc12, 256), (Adc3, 0)] {
        for o in [
            0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 48, 52, 56, 60, 64, 76, 96, 100, 104, 108, 128,
            132, 136, 140, 160, 164, 176, 180, 184, 188, 192, 196, 200, 768, 776,
        ] {
            assert_eq!(
                a.read(b, if o >= 768 { o } else { base + o }, Tick(0)),
                Ok(match o {
                    8 => 2 * P,
                    12 => Q,
                    36 | 180 | 188 => 0x3ffffff,
                    _ => 0,
                })
            );
        }
    }
}
#[test]
fn calibration_and_linear_words() {
    let mut a = cold();
    w(&mut a, 8, 0, 0);
    w(&mut a, 8, P, 0);
    assert_eq!(r(&mut a, 0, 99), 0);
    assert_eq!(r(&mut a, 0, 100), 4096);
    w(&mut a, 8, P | Q, 100);
    assert_eq!(a.next_event(), Some(Tick(2660)));
    w(&mut a, 8, P | Q | 65536 | 1 << 30, 2660);
    let t = 332680;
    assert_eq!(r(&mut a, 8, t - 1) & Q, Q);
    assert_eq!(r(&mut a, 8, t) & (L | Q), L);
    assert_ne!(r(&mut a, 196, t) & 2047, 0);
    assert_ne!(r(&mut a, 196, t) >> 16, 0);
    w(&mut a, 8, P | L | 1, t);
    for i in (0..6).rev() {
        let bit = 1 << (22 + i);
        w(&mut a, 8, P | 1 | (L ^ bit), t + 20);
        assert_ne!(r(&mut a, 200, t + 20), 0);
        w(&mut a, 200, !0, t + 20);
        w(&mut a, 8, P | 1 | L, t + 20);
        w(&mut a, 8, P | 1 | (L ^ bit), t + 20);
        assert_eq!(
            r(&mut a, 200, t + 20),
            if i == 5 { 1023 } else { 0x3fffffff }
        );
        w(&mut a, 8, P | 1 | L, t + 20);
    }
    w(&mut a, 8, P | L | 3, t + 20);
    w(&mut a, 8, (2 * P) | L, t + 20);
    assert_eq!(r(&mut a, 196, t + 20), 0);
    assert_eq!(r(&mut a, 8, t + 20), 2 * P);
}
#[test]
fn stabilization() {
    for (res, bits) in [(0, 16), (1, 14), (2, 12), (3, 10), (5, 14), (6, 12), (7, 8)] {
        let mut a = powered();
        w(&mut a, 12, Q | res << 2, 100);
        a.set_clocks(
            Adc12,
            Clocks {
                kernel: Some((5, 3)),
                ..C
            },
            Tick(100),
        );
        w(&mut a, 8, P | 1, 100);
        let end = 100 + ((bits + 4) * 5u64).div_ceil(3);
        assert_eq!(r(&mut a, 0, end - 1) & 1, 0);
        assert_eq!(r(&mut a, 0, end) & 1, 1);
    }
}
#[test]
fn boost() {
    let mut a = powered();
    a.set_cpu_hz(64_000_000, Tick(100));
    assert_eq!(
        a.write(Adc12, 8, P | 1, !0, Tick(100)),
        Ok(Some(Limit::Boost))
    );
}
#[test]
fn locked() {
    let mut a = ready();
    for (o, v) in [(0x308, 65536), (192, 1)] {
        assert_eq!(a.write(Adc12, o, v, !0, Tick(120)), Ok(Some(Limit::Locked)));
        w(&mut a, o, 0, 120);
    }
}
macro_rules! halt {
    ($name:ident,$a:expr,$o:expr,$v:expr,$msg:literal) => {
        #[test]
        fn $name() {
            let mut a = $a;
            assert_eq!(a.write(Adc12, $o, $v, !0, Tick(120)), Err($msg));
        }
    };
}
halt!(
    deep,
    cold(),
    8,
    3 * P,
    "ADC ADVREGEN requires DEEPPWD cleared"
);
halt!(
    early,
    cold(),
    8,
    P | 1,
    "ADC regulator not ready before ADCAL/ADEN"
);
halt!(busy_cal, ready(), 8, P | Q, "ADCAL requires ADEN cleared");
halt!(
    busy_enable,
    {
        let mut a = powered();
        w(&mut a, 8, P | Q, 100);
        a
    },
    8,
    P | 1,
    "ADEN during ADCAL"
);
halt!(
    linear,
    ready(),
    8,
    P | 1 | L,
    "multiple ADC LINCALRDYW toggles"
);
halt!(not_ready, powered(), 8, P | 4, "ADC start before ADRDY");
halt!(
    resolution,
    {
        let mut a = powered();
        w(&mut a, 12, Q | 16, 100);
        a
    },
    8,
    P | 1,
    "reserved ADC RES"
);
halt!(
    prescaler,
    {
        let mut a = powered();
        w(&mut a, 776, 12 << 18, 100);
        a
    },
    8,
    P | 1,
    "reserved ADC PRESC"
);
#[test]
fn revision_v_ckmode_one_accepts_divided_sclk() {
    let mut a = powered();
    w(&mut a, 776, 65536, 100);
    a.set_clocks(
        Adc12,
        Clocks {
            sclk: Some((2, 1)),
            ..C
        },
        Tick(100),
    );
    w(&mut a, 8, P | 1, 100);
    assert_eq!(a.next_event(), Some(Tick(140)));
}
halt!(
    clock,
    {
        let mut a = powered();
        a.set_clocks(Adc12, Clocks { kernel: None, ..C }, Tick(100));
        a
    },
    8,
    P | 1,
    "ADC clock stopped"
);
#[test]
fn dual_data() {
    assert_eq!(
        cold().read(Adc12, 0x30c, Tick(0)),
        Err("unsupported ADC dual data")
    );
}
halt!(hole, cold(), 44, 0, "unknown ADC register");
fn configured(cfg: u32, os: u32) -> Adc {
    let mut a = ready();
    w(&mut a, 28, 0xfffff, 120);
    w(&mut a, 12, Q | cfg, 120);
    w(&mut a, 16, os, 120);
    a.set_pad(Pad::Pa0C, Some(1650), Tick(120));
    a
}
fn start(a: &mut Adc, t: u64) {
    w(a, 8, P | 5, t)
}
#[test]
fn table217() {
    for (off, rows) in [
        (
            0x8000,
            [[32767, 16383, 32767], [0, 0, 0], [-32768, -16384, -32768]],
        ),
        (
            0x8020,
            [
                [32735, 16367, 32735],
                [-32, -16, -32],
                [-32800, -16400, -32768],
            ],
        ),
        (
            0x7ff0,
            [[32783, 16391, 32767], [16, 8, 16], [-32752, -16376, -32752]],
        ),
    ] {
        for (mv, row) in [3300, 1650, 0].into_iter().zip(rows) {
            for (mode, expected) in row.into_iter().enumerate() {
                let mut a = configured(0, if mode == 1 { 2048 } else { 0 });
                a.set_pad(Pad::Pa0C, Some(mv), Tick(120));
                w(&mut a, 96, off | if mode == 2 { Q } else { 0 }, 120);
                start(&mut a, 120);
                assert_eq!(r(&mut a, 64, 144) as i32, expected);
            }
        }
    }
}
#[test]
fn tables218_219() {
    for (res, step) in [(0, 1), (5, 4), (6, 16), (3, 64), (7, 256)] {
        for mode in 0..8 {
            for j in 0..2 {
                let mut a = configured((res << 2) | (mode << 22), 0);
                for o in [36, 180, 188] {
                    w(&mut a, o, 32768 - step, 120)
                }
                for o in [160, 164] {
                    w(&mut a, o, 1, 120)
                }
                w(&mut a, 96, 32768, 120);
                w(&mut a, 4, 0x380, 120);
                w(&mut a, 8, P | 1 | (4 << j), 120);
                assert_eq!(
                    r(&mut a, 0, 144) & 0x380,
                    768 | if mode & (2 << j) != 0 { 128 } else { 0 }
                );
                assert!(a.irq(Adc12));
            }
        }
    }
}
#[test]
fn figure182() {
    // 1024 full-scale samples less a known offset give the figure's accumulator.
    for (shift, expected) in [(0, 0x3ffe258), (10, 0xfff9)] {
        let mut a = configured(0, 1 | (1023 << 16) | (shift << 5));
        a.set_pad(Pad::Pa0C, Some(3300), Tick(120));
        w(&mut a, 96, 65535 * 1024 - 0x3ffe258, 120);
        start(&mut a, 120);
        assert_eq!(r(&mut a, 0, 20603) & 4, 0);
        assert_eq!(r(&mut a, 64, 20604), expected);
    }
}
#[test]
fn sampling_boundary() {
    let mut a = configured(0, 0);
    start(&mut a, 120);
    a.set_pad(Pad::Pa0C, Some(3300), Tick(126));
    a.set_pad(Pad::Pa0C, None, Tick(127));
    assert_eq!(r(&mut a, 0, 127) & 6, 2);
    assert_eq!(r(&mut a, 64, 144), 65535);
}
#[test]
fn differential_switch() {
    let mut a = powered();
    a.set_pad(Pad::Pa0, Some(3300), Tick(100));
    a.set_switches(true, false, false, false, Tick(100));
    w(&mut a, 192, 2, 100);
    w(&mut a, 28, 3, 100);
    w(&mut a, 48, 64, 100);
    w(&mut a, 8, P | 1, 100);
    start(&mut a, 120);
    assert_eq!(r(&mut a, 64, 144), 0);
    a.set_switches(false, false, false, false, Tick(144));
    start(&mut a, 144);
    assert_eq!(r(&mut a, 64, 168), 32768);
}
#[test]
fn pcsel() {
    let mut a = configured(0, 0);
    w(&mut a, 28, 0, 120);
    assert_eq!(
        a.write(Adc12, 8, P | 5, !0, Tick(120)),
        Ok(Some(Limit::MissingPcsel))
    );
    assert_eq!(r(&mut a, 64, 144), 0);
}
#[test]
fn fifo_and_eoc() {
    let mut a = configured(3, 0);
    w(&mut a, 48, 1 | 1 << 12, 120);
    start(&mut a, 120);
    assert_eq!(a.peek(Adc12, 64, Tick(164)), Ok(32768));
    w(&mut a, 0, 4, 164);
    assert!(a.request(0));
    start(&mut a, 164);
    assert_eq!(r(&mut a, 64, 208), 32768);
    assert_eq!(r(&mut a, 0, 208) & 4, 0);
    assert!(a.request(0));
    assert_eq!(r(&mut a, 64, 208), 0);
    w(&mut a, 8, P | 3, 208);
    assert!(!a.request(0));
}
#[test]
fn overrun() {
    for mode in [0, 4096] {
        let mut a = configured(8195 | mode, 0);
        start(&mut a, 120);
        a.set_pad(Pad::Pa0C, None, Tick(144));
        let end = if mode == 0 { 304 } else { 164 };
        assert_eq!(r(&mut a, 0, end - 1) & 16, 0);
        assert_ne!(r(&mut a, 0, end) & 16, 0);
        assert!(!a.request(0));
        assert_eq!(r(&mut a, 64, end), if mode == 0 { 32768 } else { 0 });
        w(&mut a, 0, 16, end);
        assert_eq!(a.request(0), mode == 0);
    }
}
#[test]
fn one_shot() {
    for cont in [0, 8192] {
        let mut a = configured(cont | 1, 0);
        start(&mut a, 120);
        a.sync(Tick(144));
        assert!(a.request(0));
        a.dma_done(0);
        assert!(!a.request(0));
        assert_eq!(a.next_event(), None);
        assert_eq!(r(&mut a, 8, 200) & 4, if cont != 0 { 4 } else { 0 });
        if cont != 0 {
            w(&mut a, 8, P | 21, 200)
        }
        start(&mut a, 200);
        a.sync(Tick(224));
        assert!(a.request(0));
    }
}
#[test]
fn discontinuous() {
    let mut a = configured(3 << 16, 0);
    w(&mut a, 48, 2, 120);
    start(&mut a, 120);
    assert_eq!(r(&mut a, 8, 164) & 4, 0);
    assert_eq!(r(&mut a, 0, 164) & 8, 0);
    start(&mut a, 164);
    assert_ne!(r(&mut a, 0, 188) & 8, 0);
}
#[test]
fn figure172() {
    let mut a = configured(0x6000, 0);
    start(&mut a, 120);
    a.sync(Tick(200));
    assert_eq!(a.next_event(), None);
    w(&mut a, 0, 4, 200);
    assert_eq!(r(&mut a, 0, 220) & 4, 4);
    assert_eq!(r(&mut a, 64, 220), 32768);
    assert_eq!(a.next_event(), Some(Tick(223)));
}
#[test]
fn figures184_185() {
    for (os, end) in [(1, 236), (1025, 256), (1027, 316)] {
        let mut a = configured(0, os | 3 << 16);
        start(&mut a, 120);
        w(&mut a, 8, P | 13, 150);
        assert_eq!(r(&mut a, 0, end - 1) & 4, 0);
        assert_eq!(r(&mut a, 64, end), 4 * 32768);
        assert_eq!(
            r(&mut a, 128, end),
            if os == 1027 { 4 * 32768 } else { 32768 }
        );
    }
}
#[test]
fn injected_ranks() {
    let mut a = configured(0, 0);
    w(&mut a, 76, 3 | 1 << 15 | 1 << 27, 120);
    w(&mut a, 8, P | 9, 120);
    assert_eq!(r(&mut a, 0, 204) & 0x62, 0x60);
    for (o, v) in [(128, 32768), (132, 0), (136, 32768), (140, 0)] {
        assert_eq!(r(&mut a, o, 204), v)
    }
    assert_eq!(r(&mut a, 0, 204) & 0x60, 64);
}
macro_rules! reject {
    ($name:ident,$cfg:expr,$os:expr,$msg:literal) => {
        halt!($name, configured($cfg, $os), 8, P | 5, $msg);
    };
}
reject!(dfsdm, 2, 0, "unsupported ADC DFSDM");
reject!(jauto, 1 << 25, 0, "unsupported ADC JAUTO");
reject!(reserved_ovss, 0, 12 << 5, "unsupported ADC OVSS");
reject!(table220, 0, 3, "unsupported ADC oversampling combination");
reject!(rshift, 8, 2048, "unsupported ADC offset format");
#[test]
fn continuous_disc() {
    let mut a = configured(0x32000, 0);
    start(&mut a, 120);
    assert_eq!(r(&mut a, 8, 144) & 4, 0);
}
halt!(
    ssate,
    {
        let mut a = configured(0, 2048);
        w(&mut a, 96, Q | 1, 120);
        a
    },
    8,
    P | 5,
    "unsupported ADC offset format"
);
halt!(
    queue,
    {
        let mut a = ready();
        w(&mut a, 12, 0, 120);
        a
    },
    76,
    1,
    "unsupported ADC injected queue"
);
halt!(
    dual,
    {
        let mut a = powered();
        w(&mut a, 776, 1, 100);
        w(&mut a, 8, P | 1, 100);
        a
    },
    8,
    P | 5,
    "unsupported ADC dual mode"
);
halt!(
    channel,
    {
        let mut a = ready();
        w(&mut a, 48, 20 << 6, 120);
        a
    },
    8,
    P | 5,
    "ADC channel out of range"
);
halt!(
    negative,
    {
        let mut a = powered();
        w(&mut a, 192, 1, 100);
        w(&mut a, 8, P | 1, 100);
        a
    },
    8,
    P | 5,
    "ADC channel without negative pad"
);
#[test]
fn dac() {
    let mut a = cold();
    w(&mut a, 264, P, 0);
    w(&mut a, 264, P | 1, 100);
    w(&mut a, 304, 16 << 6, 120);
    assert_eq!(
        a.write(Adc12, 264, P | 5, !0, Tick(120)),
        Err("unsupported ADC DAC input")
    );
}
#[test]
fn internal() {
    for ch in 17..20 {
        for enabled in [false, true] {
            let mut a = cold();
            for (o, v, t) in [
                (776, if enabled { 1 << (41 - ch) } else { 0 }, 0),
                (8, P, 0),
                (8, P | 1, 100),
                (28, 1 << ch, 120),
                (48, ch << 6, 120),
            ] {
                assert_eq!(a.write(Adc3, o, v, !0, Tick(t)), Ok(None));
            }
            let result = a.write(Adc3, 8, P | 5, !0, Tick(120));
            if enabled {
                assert_eq!(result, Ok(None));
                assert_eq!(
                    a.read(Adc3, 64, Tick(144)),
                    Ok([825, 620, 1216][ch as usize - 17] * 65536 / 3300)
                )
            } else {
                assert_eq!(result, Err("ADC internal channel disabled"))
            }
        }
    }
}
#[test]
fn burst() {
    let mut a = configured(8195, 0);
    start(&mut a, 120);
    a.sync(Tick(204));
    assert!(a.burst_request(0));
    r(&mut a, 64, 204);
    assert!(!a.burst_request(0));
}
reject!(trgo2, 1024 | 8 << 5, 0, "unsupported ADC TRGO2");
reject!(hrtim, 1024 | 16 << 5, 0, "unsupported ADC HRTIM");
reject!(lptim, 1024 | 18 << 5, 0, "unsupported ADC LPTIM");
reject!(reserved, 1024 | 21 << 5, 0, "reserved ADC trigger");
const EXT: u32 = 1024 | (6 << 5);
const JEXT: u32 = 256 | (6 << 2);
#[test]
fn figures173_174() {
    for disc in [false, true] {
        let mut a = configured(EXT | 16384 | if disc { 0x130000 } else { 0 }, 0);
        w(&mut a, 48, 2, 120);
        w(&mut a, 76, JEXT | 1, 120);
        w(&mut a, 8, P | 13, 120);
        a.exti_edge(11, 2, Tick(120));
        assert_eq!(a.next_event(), None);
        a.exti_edge(11, 1, Tick(120));
        a.sync(Tick(144));
        assert_eq!(a.next_event(), None);
        a.exti_edge(15, 2, Tick(144));
        a.sync(Tick(168));
        if disc {
            a.exti_edge(15, 2, Tick(168));
        }
        let t = if disc { 192 } else { 188 };
        assert_eq!(r(&mut a, 0, t) & 68, 68);
        a.exti_edge(15, 2, Tick(t));
        assert_eq!(a.next_event(), None);
        r(&mut a, 64, t);
        assert_eq!(a.next_event(), Some(Tick(t + 3)));
        assert_eq!(r(&mut a, 0, t + 20) & 4, 4);
    }
}
#[test]
fn figure186() {
    let mut a = configured(EXT, (3 << 16) | 1537);
    w(&mut a, 76, JEXT, 120);
    w(&mut a, 8, P | 13, 120);
    a.exti_edge(11, 1, Tick(120));
    a.exti_edge(11, 1, Tick(144));
    a.exti_edge(15, 2, Tick(150));
    a.sync(Tick(176));
    assert_eq!(a.next_event(), Some(Tick(179)));
    for t in [196, 220, 244] {
        assert_eq!(r(&mut a, 0, t) & 4, 0);
        a.exti_edge(11, 1, Tick(t))
    }
    assert_eq!(r(&mut a, 64, 268), 131072);
}
#[test]
fn timer_trigger() {
    use mimop_stm32h743::tim::{Tim, TimId, reg::*};
    let mut timers = TimId::ALL.map(Tim::new);
    let i = TimId::Tim3 as usize;
    let mut a = configured(1024 | 4 << 5, 0);
    start(&mut a, 120);
    assert!(a.watches(i));
    assert!(!a.watches(0));
    let t = &mut timers[i];
    t.set_clock(true, 1, Tick(120));
    for (o, v) in [(CR2, 32), (ARR, 9), (CR1, 1)] {
        assert_eq!(t.write(o, v, !0, Tick(120)), None)
    }
    let due = a.trigger_deadline(&timers).unwrap();
    let (_, e) = timers[i].sync_edges(due);
    a.timer_edges(i, e, due);
    assert_eq!(r(&mut a, 64, due.0 + 24), 32768);
}
#[test]
fn pending_trigger_waits_for_jeos() {
    let mut a = configured(EXT | 16384, 0);
    w(&mut a, 76, JEXT, 120);
    w(&mut a, 8, P | 13, 120);
    a.exti_edge(15, 2, Tick(120));
    a.exti_edge(11, 1, Tick(125));
    a.sync(Tick(160));
    assert_eq!(a.next_event(), None);
    w(&mut a, 0, 64, 160);
    assert_eq!(r(&mut a, 64, 180), 32768);
}
#[test]
fn clock_stop_and_change() {
    let mut a = cold();
    w(&mut a, 28, 1, 0);
    w(&mut a, 8, P, 0);
    a.set_cpu_hz(20_000_000, Tick(50));
    assert_eq!(a.next_event(), Some(Tick(150)));
    a.set_cpu_hz(10_000_000, Tick(150));
    for (cmd, len) in [(Q, 2560), (1, 20), (5, 4), (0, 3), (0, 17)] {
        let now = if cmd == Q {
            150
        } else {
            a.next_event().unwrap().0
        };
        if cmd != 0 {
            w(&mut a, 8, P | cmd, now)
        } else {
            a.sync(Tick(now))
        }
        a.set_clocks(Adc12, Clocks { kernel: None, ..C }, Tick(now + 1));
        assert_eq!(a.next_event(), None);
        a.set_clocks(
            Adc12,
            Clocks {
                kernel: Some((2, 1)),
                ..C
            },
            Tick(now + 51),
        );
        assert_eq!(a.next_event(), Some(Tick(now + 51 + 2 * (len - 1))));
        let due = a.next_event().unwrap();
        a.set_clocks(Adc12, C, Tick(due.0 - 2));
    }
}
#[test]
fn no_drift() {
    let mut a = configured(8192, 0);
    a.set_clocks(
        Adc12,
        Clocks {
            kernel: Some((7, 3)),
            ..C
        },
        Tick(120),
    );
    start(&mut a, 120);
    for n in 1..=100000 {
        for _ in 0..if n == 1 { 2 } else { 1 } {
            a.sync(a.next_event().unwrap())
        }
        let end = Tick(120 + ((4 + 20 * n) * 7u64).div_ceil(3));
        assert_eq!(a.next_event(), Some(end));
        a.sync(end);
    }
}
#[test]
fn horizon() {
    let mut a = configured(8192, 0);
    start(&mut a, u64::MAX - 24);
    a.sync(Tick(u64::MAX));
    assert_eq!(a.next_event(), None);
    assert!(a.valid(Tick(u64::MAX), [C; 2]));
}
#[test]
fn reject_corruption() {
    let mut a = configured(0, 0);
    start(&mut a, 120);
    assert!(!a.valid(Tick(119), [C; 2]));
    assert!(!a.valid(Tick(120), [Clocks::default(); 2]));
    for (field, value) in [("remaining", 0), ("remaining", 330021)] {
        let mut v = serde_json::to_value(&a).unwrap();
        v["units"][0][field] = value.into();
        assert!(
            !serde_json::from_value::<Adc>(v)
                .unwrap()
                .valid(Tick(120), [C; 2])
        );
    }
}
use proptest::prelude::*;
fn running(n: u64, d: u64, os: u32) -> Adc {
    let mut a = configured(8195, os);
    a.set_cpu_hz(1_000_000, Tick(120));
    a.set_clocks(
        Adc12,
        Clocks {
            kernel: Some((n, d)),
            ..C
        },
        Tick(120),
    );
    start(&mut a, 120);
    a
}
proptest! {
    #[test]
    fn every_tick(n in 1..21u64, d in 1..12u64, os in 0..8u32, end in 150..1500u64) {
        let mut a = running(n, d, 1 | os << 16);
        let mut b = a.clone();
        for t in 121..=end {
            a.sync(Tick(t))
        }
        while let Some(t) = b.next_event().filter(|t| t.0 <= end) {
            b.sync(t)
        }
        b.sync(Tick(end));
        prop_assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
    }
    #[test]
    fn restore(n in 1..11u64, d in 1..11u64, mid in 120..700u64) {
        let mut a = running(n, d, 1027 | 3 << 16);
        let mut b = a.clone();
        w(&mut a, 8, P | 13, 120);
        w(&mut b, 8, P | 13, 120);
        b.sync(Tick(mid));
        let mut b: Adc = serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
        let clocks = [
            Clocks {
                kernel: Some((n, d)),
                ..C
            },
            C,
        ];
        prop_assert!(b.valid(Tick(mid), clocks));
        a.sync(Tick(1001));
        b.sync(Tick(1001));
        prop_assert_eq!(
            serde_json::to_vec(&a).unwrap(),
            serde_json::to_vec(&b).unwrap()
        );
    }
    #[test]
    fn reachable(ops in prop::collection::vec((0..18usize, any::<u32>(), 0..50u64), 1..100)) {
        let mut a = configured(8195, 0);
        let mut t = 120;
        start(&mut a, t);
        for (op, v, delta) in ops {
            t += delta;
            let now = Tick(t);
            match op {
                0..=6 => {
                    let _ = a.write(Adc12, 8, P | [1, 5, 9, 13, 17, 33, 3][op], !0, now);
                }
                7 => {
                    a.sync(now);
                    a.dma_done(0)
                }
                8 => {
                    r(&mut a, 64, t);
                }
                9 => a.exti_edge(11, 1, now),
                10 => a.set_pad(Pad::Pa0C, Some(v), now),
                _ => {
                    let _ = a.write(Adc12, [0, 12, 16, 28, 48, 76, 96][op - 11], v, !0, now);
                }
            }
            prop_assert!(a.valid(now, [C; 2]));
        }
    }
}

#[test]
fn svd_reset_exceptions() {
    let xml = include_str!("../../../third_party/cmsis-svd-stm32/stm32h7/STM32H743.svd");
    let doc = roxmltree::Document::parse(xml).unwrap();
    let mut a = cold();
    let adc = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral")
                && n.children()
                    .any(|c| c.has_tag_name("name") && c.text() == Some("ADC3"))
        })
        .unwrap();
    for reg in adc.descendants().filter(|n| n.has_tag_name("register")) {
        let field = |tag: &str| {
            u32::from_str_radix(
                reg.children()
                    .find(|c| c.has_tag_name(tag))
                    .unwrap()
                    .text()
                    .unwrap()
                    .trim_start_matches("0x"),
                16,
            )
            .unwrap()
        };
        let o = field("addressOffset");
        // RM0433 §25.6 overrides the SVD's older power, queue and threshold defaults.
        assert_eq!(
            a.read(Adc3, o, Tick(0)).unwrap() != field("resetValue"),
            matches!(o, 8 | 12 | 32 | 36 | 180 | 188)
        );
    }
}
#[test]
fn full_sequence() {
    let mut a = configured(0, 0);
    w(&mut a, 48, 15, 120);
    w(&mut a, 60, 1 << 6, 120);
    start(&mut a, 120);
    for n in 0..16 {
        let t = 144 + 20 * n;
        assert_eq!(r(&mut a, 64, t), if n == 15 { 0 } else { 32768 });
        assert_eq!(r(&mut a, 0, t) & 8, if n == 15 { 8 } else { 0 });
    }
}
#[test]
fn active_locks_and_lanes() {
    let mut a = configured(0, 0);
    start(&mut a, 120);
    for o in [4, 12, 16, 20, 28, 48, 96, 192, 196, 776] {
        let v = r(&mut a, o, 121);
        w(&mut a, o, v, 121);
        let change = match o {
            4 | 12 => 4,
            776 => 65536,
            _ => 1,
        };
        assert_eq!(
            a.write(Adc12, o, v ^ change, !0, Tick(121)),
            Ok(Some(Limit::Locked))
        );
        assert_eq!(r(&mut a, o, 121), v);
    }
    assert_eq!(a.write(Adc12, 8, 16, 255, Tick(122)), Ok(None));
    assert_eq!(r(&mut a, 8, 122), P | 1);
    assert_eq!(a.next_event(), None);
}
#[test]
fn signed_shift_and_priority() {
    let mut a = configured(7 << 2, 7 << 28);
    w(&mut a, 100, 0xff00, 120);
    w(&mut a, 104, 0x100, 120);
    start(&mut a, 120);
    assert_eq!(r(&mut a, 64, 136) as i32, -127 << 7);
}
#[test]
fn large_continuous_jump() {
    for cfg in [8192, 12288] {
        let mut a = configured(cfg, 0);
        start(&mut a, 120);
        a.sync(Tick(u64::MAX));
        assert!(a.valid(Tick(u64::MAX), [C; 2]));
        assert_eq!(r(&mut a, 0, u64::MAX) & 28, 28);
    }
}
#[test]
fn reconfigure_between_discontinuous_starts() {
    let mut a = configured(65536, 0);
    w(&mut a, 48, 1 | (1 << 12), 120);
    start(&mut a, 120);
    assert_eq!(r(&mut a, 64, 144), 32768);
    w(&mut a, 48, 1 | (1 << 12) | (1 << 6), 144);
    w(&mut a, 48, 1 | (1 << 12), 144);
    start(&mut a, 144);
    assert_eq!(r(&mut a, 64, 168), 32768);
}
#[test]
fn deep_power_down_disables_ldo() {
    let mut a = powered();
    w(&mut a, 8, 3 * P, 100);
    assert_eq!(r(&mut a, 8, 100), 2 * P);
    assert_eq!(r(&mut a, 0, 100) & 4096, 0);
}
#[test]
fn live_injected_format() {
    let mut a = configured(0, 2);
    w(&mut a, 8, P | 9, 120);
    assert_eq!(
        a.write(Adc12, 16, 2 | 15 << 5, !0, Tick(121)),
        Err("unsupported ADC OVSS")
    );
    assert_eq!(r(&mut a, 16, 121), 2);
}
#[test]
fn adc2_common_status_and_reset() {
    let mut a = cold();
    a.set_pad(Pad::Pf13, Some(3300), Tick(0));
    a.reset(Adc12, Tick(0));
    for (o, v, t) in [
        (8, P, 0),
        (8, P | 1, 100),
        (28, 4, 120),
        (48, 128, 120),
        (4, 4, 120),
        (8, P | 5, 120),
    ] {
        w(&mut a, 256 + o, v, t)
    }
    assert_eq!(r(&mut a, 768, 144), 15 << 16);
    assert!(a.irq(Adc12));
    assert_eq!(r(&mut a, 320, 144), 65535);
    assert!(!a.irq(Adc12));
}

#[test]
fn synchronous_bringup_without_pll() {
    for (mode, div) in [(1, 1), (2, 2), (3, 4)] {
        let mut a = cold();
        a.set_clocks(Adc12, Clocks { kernel: None, ..C }, Tick(0));
        w(&mut a, 776, mode << 16, 0);
        w(&mut a, 8, 0, 0);
        w(&mut a, 8, P, 0);
        w(&mut a, 12, Q | 6 << 2, 100);
        w(&mut a, 8, P | Q, 100);
        let calibrated = 100 + 2560 * div;
        w(&mut a, 0, 1, calibrated);
        w(&mut a, 8, P | 1, calibrated);
        let ready = calibrated + 16 * div;
        assert_eq!(r(&mut a, 0, ready) & 1, 1);
        w(&mut a, 0, 1, ready);
        w(&mut a, 28, 1, ready);
        start(&mut a, ready);
        assert_eq!(r(&mut a, 0, ready + 20 * div) & 12, 12);
    }
}

#[test]
fn factory_linear_load_and_injected_start() {
    let mut a = ready();
    let mut cr = P | 1;
    for i in (0..6).rev() {
        w(&mut a, 200, i + 20, 120);
        cr |= 1 << (22 + i);
        w(&mut a, 8, cr, 120);
        assert_eq!(r(&mut a, 8, 120), cr);
    }
    w(&mut a, 28, 1 << 3, 120);
    w(&mut a, 76, 3 << 9, 120);
    a.set_pad(Pad::Pa6, Some(3300), Tick(120));
    w(&mut a, 8, cr | 8, 120);
    assert_eq!(r(&mut a, 128, 144), 65535);
    assert_eq!(r(&mut a, 8, 144), cr);
}
#[test]
fn asynchronous_prescalers() {
    for (code, div) in [1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256]
        .into_iter()
        .enumerate()
    {
        let mut a = powered();
        w(&mut a, 776, (code as u32) << 18, 100);
        w(&mut a, 8, P | 1, 100);
        assert_eq!(a.next_event(), Some(Tick(100 + 20 * div)));
    }
}

#[test]
fn oversampling_shifts_right_eleven_bits() {
    let mut a = configured(0, 1 | 11 << 5 | 1 << 16);
    start(&mut a, 120);
    assert_eq!(r(&mut a, 64, 164), 32);
}
#[test]
fn internal_sources_can_change_while_enabled_until_either_group_starts() {
    for command in [4, 8] {
        let mut a = configured(0, 0);
        let sources = 7 << 22;
        w(&mut a, 776, sources, 120);
        assert_eq!(r(&mut a, 776, 120), sources);
        w(&mut a, 8, P | 1 | command, 120);
        assert_eq!(
            a.write(Adc12, 776, 0, !0, Tick(120)),
            Ok(Some(Limit::Locked))
        );
        assert_eq!(r(&mut a, 776, 120), sources);
        w(&mut a, 776, 0, 144);
        assert_eq!(r(&mut a, 776, 144), 0);
    }
}
#[test]
fn one_shot_discards_unread_samples_but_preserves_dr() {
    let mut a = configured(8193, 0);
    start(&mut a, 120);
    assert_eq!(r(&mut a, 64, 144), 32768);
    a.sync(Tick(184));
    assert!(a.request(0));
    a.dma_done(0);
    assert_eq!(r(&mut a, 64, 184), 32768);
    w(&mut a, 8, P | 21, 184);
    a.set_pad(Pad::Pa0C, None, Tick(184));
    start(&mut a, 184);
    assert!(!a.request(0));
    assert_eq!(r(&mut a, 64, 208), 0);
}
