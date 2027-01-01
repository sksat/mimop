mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::gpio::PortId;
const X: u32 = 0x58000000;
const T: u32 = 0x40000000;
const G: u32 = 0x58020000;
const B: u32 = 1 << 13;

#[test]
fn software_request_and_shared_pending() {
    let mut b = bus();
    assert_eq!(r(&mut b, X + 128), 0xffc00000);
    assert_eq!(r(&mut b, X + 0x90), 0xfff5_ffff);
    assert_eq!(r(&mut b, X + 0xa0), 0x018b_ffff);
    for (bank, bit) in [(0, 32), (1, 1 << 17), (2, 1 << 20)] {
        let sw = X + 32 * bank + 8;
        let im = X + 128 + 16 * bank;
        w(&mut b, im, u32::MAX);
        w(&mut b, sw, bit);
        assert_eq!(r(&mut b, sw), 0);
        assert_eq!(r(&mut b, im + 8), bit);
        if bank == 0 {
            w(&mut b, sw, 64);
            w(&mut b, im + 8, 64);
            assert!(b.irq_line(23));
        }
        w(&mut b, im + 8, bit);
        assert_eq!(r(&mut b, sw), 0);
        assert!(!b.irq_line(23));
    }
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn pc13_edge_routing_and_restore() {
    for (rise, fall) in [(true, false), (false, true), (true, true)] {
        let mut s = program(&[0xe7fe]);
        for (a, v) in [
            (R + 0xe0, 4),
            (G + 0x800, 0),
            (R + 0xf4, 2),
            (X + 0x414, 0x20),
            (X + 128, B),
            (X, B * u32::from(rise)),
            (X + 4, B * u32::from(fall)),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.bus_mut().gpio_mut(PortId::C).set_external(13, Some(true));
        s.step_one();
        assert_eq!(s.snapshot().scs.nvic_pending[1] & 256 != 0, rise);
        let mut s = s.fork().unwrap();
        assert_eq!(s.cpu_read32(X + 136).unwrap() != 0, rise);
        s.cpu_write32(X + 136, B).unwrap();
        s.bus_mut()
            .gpio_mut(PortId::C)
            .set_external(13, Some(false));
        s.step_one();
        assert_eq!(s.cpu_read32(X + 136).unwrap() != 0, fall);
    }
}
#[test]
fn event_only_wakes_wfe() {
    let mut s = program(&[0xbf20, 0x2001, 0xe7fe]);
    s.cpu_write32(X + 132, 1).unwrap();
    s.step_one();
    assert!(s.is_sleeping());
    s.cpu_write32(X + 8, 1).unwrap();
    s.run_until(Tick(4));
    assert!(!s.is_sleeping());
    assert_eq!(s.cpu().reg.r[0], 1);
    assert_eq!(s.cpu_read32(X + 136), Ok(0));
    assert_eq!(s.cpu_read32(X + 8), Ok(0));
    assert_eq!(s.snapshot().scs.nvic_pending[0], 0);
}
#[test]
fn timer_domains() {
    // 64 CPU ticks at HPRE /2, RM0433 Table 52.
    for (code, counts) in [
        (0, [32, 32]),
        (4, [32, 32]),
        (5, [16, 32]),
        (6, [8, 16]),
        (7, [4, 8]),
    ] {
        for (pre, count) in counts.into_iter().enumerate() {
            let mut b = bus();
            w(&mut b, R + 24, 8);
            w(&mut b, R + 28, code << 4);
            w(&mut b, R + 16, (pre as u32) << 15);
            w(&mut b, R + 0xe8, 1);
            w(&mut b, R + 0xf0, 1);
            let tim1 = 0x4001_0000;
            for a in [T, tim1] {
                w(&mut b, a + 44, 999);
                w(&mut b, a, 1);
            }
            b.sync(Tick(64));
            assert_eq!(r(&mut b, T + 36), count);
            assert_eq!(r(&mut b, tim1 + 36), 32);
            w(&mut b, R + 28, code << 8);
            b.sync(Tick(128));
            assert_eq!(r(&mut b, T + 36), count + 32);
            assert_eq!(r(&mut b, tim1 + 36), 32 + count);
        }
    }
}
#[test]
fn compare_wrap_and_prescaler() {
    let mut b = bus();
    w(&mut b, R + 0xe8, 1);
    w(&mut b, T + 44, u32::MAX);
    w(&mut b, T + 36, u32::MAX - 2);
    for i in 0..4 {
        w(&mut b, T + 52 + 4 * i, i + 1);
    }
    w(&mut b, T + 12, 31);
    w(&mut b, T, 1);
    for i in 0..5 {
        let due = Tick(3 + i);
        assert_eq!(b.next_event(), Some(due));
        b.sync(due);
        assert!(b.irq_line(28));
        assert_eq!(r(&mut b, T + 16), 1 << i);
        w(&mut b, T + 16, 0);
    }
    w(&mut b, T + 40, 7);
    w(&mut b, T + 20, 1);
    w(&mut b, T + 16, 0);
    assert_eq!(b.next_event(), Some(Tick(15)));
    w(&mut b, R + 28, 6 << 4);
    assert_eq!(b.next_event(), Some(Tick(39)));
    w(&mut b, R + 0x90, 1);
    assert_eq!(b.next_event(), None);
    w(&mut b, R + 0x90, 0);
    assert_eq!(r(&mut b, T + 44), u32::MAX);
    w(&mut b, T + 12, 1 << 14);
    assert_eq!(r(&mut b, T + 12), 1 << 14);
    assert_eq!(b.take_unsupported(), None);
}
#[test]
fn wfi_timer_batch_equivalence() {
    let mut s = program(&[0xbf30, 0xe7fe]);
    for (a, v) in [
        (R + 0xe8, 1),
        (T + 44, 63),
        (T + 12, 1),
        (0xe000e100, 1 << 28),
        (T, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(21));
    assert!(s.is_sleeping());
    let mut f = s.fork().unwrap();
    for _ in 21..65 {
        assert!(s.step_one());
    }
    f.run_until(Tick(65));
    assert_eq!(s.snapshot().scs.icsr & 511, 44);
    assert_eq!(s.snapshot(), f.snapshot());
    assert_eq!(s.save_state().unwrap(), f.save_state().unwrap());
}
#[test]
fn pwm_output_and_exti() {
    let mut b = bus();
    for (a, v) in [
        (R + 0xe0, 1),
        (G, 2),
        (G + 32, 1),
        (R + 0xe8, 1),
        (T + 44, 9),
        (T + 52, 4),
        (T + 24, 96),
        (T + 32, 1),
        (T, 1),
        (X + 4, 1),
        (X + 128, 1),
    ] {
        w(&mut b, a, v);
    }
    assert_eq!(r(&mut b, G + 16) & 1, 1);
    assert_eq!(b.next_event(), Some(Tick(4)));
    b.sync(Tick(4));
    assert_eq!(r(&mut b, G + 16) & 1, 0);
    assert!(b.irq_line(6));
    assert_eq!(b.next_event(), Some(Tick(10)));
}

#[test]
fn saved_pwm_preserves_compare_and_routes() {
    let mut s = program(&[0xe7fe]);
    for (a, v) in [
        (R + 0xe0, 1),
        (G, 2),
        (G + 32, 1),
        (R + 0xe8, 1),
        (T + 44, 9),
        (T + 52, 4),
        (T + 24, 48),
        (T + 32, 1),
        (T, 1),
        (X, 1),
        (X + 128, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(2));
    let mut copy = program(&[0xe7fe]);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(31));
    for _ in 2..31 {
        copy.step_one();
    }
    assert_eq!(s.gpio_levels(PortId::A) & 1, 1);
    assert_eq!(s.snapshot(), copy.snapshot());
    assert!(s.save_state().unwrap() == copy.save_state().unwrap());
}

#[test]
fn timer_register_widths_and_reset() {
    for (base, bit, channels, wide, advanced) in [
        (0x40010000, 0, 4, false, true),
        (0x40010400, 1, 4, false, true),
        (0x40014000, 16, 2, false, true),
        (0x40014400, 17, 1, false, true),
        (0x40014800, 18, 1, false, true),
        (T, 0, 4, true, false),
        (T + 1024, 1, 4, false, false),
        (T + 2048, 2, 4, false, false),
        (T + 3072, 3, 4, true, false),
        (T + 4096, 4, 0, false, false),
        (T + 5120, 5, 0, false, false),
        (T + 6144, 6, 2, false, false),
        (T + 7168, 7, 1, false, false),
        (T + 8192, 8, 1, false, false),
    ] {
        let mut b = bus();
        let (en, rst) = if base >= 0x40010000 {
            (R + 240, R + 152)
        } else {
            (R + 232, R + 144)
        };
        w(&mut b, en, 1 << bit);
        for offset in [36, 44, 52, 56, 60, 64] {
            w(&mut b, base + offset, u32::MAX);
            let expected = if offset >= 52 + 4 * channels {
                0
            } else if wide {
                u32::MAX
            } else {
                65535
            };
            assert_eq!(r(&mut b, base + offset), expected, "{base:x} {offset}");
        }
        w(&mut b, base + 48, 3);
        w(&mut b, base + 68, 32768);
        assert_eq!(r(&mut b, base + 48), if advanced { 3 } else { 0 });
        assert_eq!(r(&mut b, base + 68), if advanced { 32768 } else { 0 });
        w(&mut b, base + 12, 1);
        w(&mut b, base + 20, 1);
        w(&mut b, en, 0);
        assert!(!(0..150).any(|irq| b.irq_line(irq)), "{base:x}");
        w(&mut b, rst, 1 << bit);
        w(&mut b, rst, 0);
        w(&mut b, en, 1 << bit);
        assert_eq!(r(&mut b, base + 44), if wide { u32::MAX } else { 65535 });
        assert_eq!(b.take_unsupported(), None);
    }
}

#[test]
fn gpio_event_without_irq_survives_until_wfe() {
    let mut s = program(&[0xbf20, 0xbf20, 0xe7fe]);
    for (a, v) in [(R + 224, 1), (G, 0), (X, 1), (X + 132, 1)] {
        s.cpu_write32(a, v).unwrap();
    }
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
    s.sample_gpio_inputs();
    assert!(s.event_register());
    assert_eq!(s.cpu_read32(X + 136), Ok(0));
    assert_eq!(s.cpu_read32(X + 8), Ok(0));
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert!(s.step_one());
    assert!(s.is_sleeping());
}

#[test]
fn capture_read_deasserts_the_irq_at_the_instruction_boundary() {
    let mut s = program(&[0x6808, 0xe7fe]);
    s.cpu_mut().r[1] = T + 52;
    for (a, v) in [
        (R + 224, 1),
        (G, 2),
        (G + 32, 1),
        (R + 232, 1),
        (T + 44, 999),
        (T + 36, 41),
        (T + 24, 1),
        (T + 32, 1),
        (T + 12, 2),
        (T, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
    s.sample_gpio_inputs();
    assert!(s.bus().irq_line(28));
    s.run_until(Tick(1));
    assert_eq!(s.cpu().reg.r[0], 41);
    assert_eq!(s.snapshot().scs.nvic_line[0] & (1 << 28), 0);
}

#[test]
fn gpio_event_wakes_at_injection_tick() {
    let mut s = program(&[0xbf20, 0xe7fe]);
    for (a, v) in [(R + 224, 1), (G, 0), (X, 1), (X + 132, 1)] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(42));
    assert!(s.is_sleeping());
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
    s.sample_gpio_inputs();
    assert_eq!(s.current_tick(), Tick(42));
    assert!(!s.is_sleeping());
    assert!(!s.event_register());
}

#[test]
fn timer_capture_route_starts_at_current_pad_level() {
    let mut s = program(&[0xe7fe]);
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
    for (a, v) in [
        (R + 224, 1),
        (G, 0),
        (R + 232, 1),
        (T + 44, 999),
        (T + 24, 1),
        (T + 32, 1),
        (T + 12, 2),
        (T, 1),
        (G + 32, 1),
        (G, 2),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert!(!s.bus().irq_line(28));
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(false));
    s.sample_gpio_inputs();
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
    s.sample_gpio_inputs();
    assert!(s.bus().irq_line(28));
}

#[test]
fn swier_retriggers_after_event_without_pending_clear() {
    let mut b = bus();
    w(&mut b, X + 132, 1);
    w(&mut b, X + 8, 1);
    w(&mut b, X + 128, 1);
    w(&mut b, X + 8, 1);
    assert_eq!(r(&mut b, X + 136), 1);
}

// RM0433 §§39.4.2–3, table 341. CNT_EN includes the gate, even with CEN high.
#[test]
fn gated_master_and_extended_itr_do_not_alias() {
    let mut b = bus();
    let t3 = T + 0x400;
    let t4 = T + 0x800;
    w(&mut b, R + 0xe8, 7);
    w(&mut b, T + 4, 16);
    w(&mut b, t3 + 4, 16);
    w(&mut b, t3 + 8, 0x95);
    w(&mut b, t4 + 8, 0x25);
    w(&mut b, t4, 1);
    w(&mut b, t3, 1);
    b.sync(Tick(4));
    assert_eq!(r(&mut b, t4 + 36), 0);
    w(&mut b, T, 1);
    b.sync(Tick(9));
    assert_eq!(r(&mut b, t4 + 36), 5);
    w(&mut b, T, 0);
    w(&mut b, t3 + 8, 0);
    w(&mut b, t3 + 8, 0x10_0005);
    assert_eq!(r(&mut b, t3 + 8), 0x10_0005);
    w(&mut b, T, 1);
    b.sync(Tick(16));
    assert_eq!(r(&mut b, t3 + 36), 5);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §§20.3, 20.6. COMP1 and COMP2 share IRQ 137 across the two pending bits.
#[test]
fn comparator_pending_bits_hold_shared_line() {
    let mut s = program(&[0xe7fe]);
    let both = 3 << 20;
    s.cpu_write32(X + 128, both).unwrap();
    s.cpu_write32(X + 8, both).unwrap();
    assert!(s.step_one());
    assert!(s.scs().nvic.is_pending(137));
    for (line, still_high) in [(20, true), (21, false)] {
        s.cpu_write32(X + 136, 1 << line).unwrap();
        s.cpu_write32(0xe000_e290, 1 << 9).unwrap();
        assert!(s.step_one());
        assert_eq!(s.scs().nvic.is_pending(137), still_high);
    }
}

// RM0433 §39.4.3 Table 341. USB2 is ITR6 on TIM2 and ITR8 on TIM5.
#[test]
fn usb2_sof_external_clock() {
    use mimop::time::Tick;
    use mimop_stm32_common::ip::tim::TimDmaRequests;
    use mimop_stm32h743::tim::{Tim, TimId, reg};
    let mut bank = [Tim::new(TimId::Tim2), Tim::new(TimId::Tim5)];
    let mut requests = TimDmaRequests::<2>::default();
    for (i, t) in bank.iter_mut().enumerate() {
        t.set_clock(true, 1, Tick(0));
        for (off, v) in [
            (reg::ARR, 99),
            (reg::SMCR, 0x100027 + (i as u32) * 32),
            (reg::CR1, 1),
        ] {
            assert_eq!(requests.write(i, t, off, v, !0, Tick(0)), None);
        }
    }
    for n in 1..=3 {
        assert!(requests.usb_sof(&mut bank, Tick(n * 100)));
        for t in &bank {
            assert_eq!(t.peek(reg::CNT), n as u32);
        }
    }
}
