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
halt!(
    hpre,
    {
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
        a
    },
    8,
    P | 1,
    "ADC CKMODE=1 requires HPRE=1"
);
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
