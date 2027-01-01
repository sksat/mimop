mod common;
use common::*;
use mimop::state::SaveState;
const D: u32 = 0x40007400;
const GATE: u32 = 1 << 29;

#[test]
fn clock_formats_and_reset() {
    let mut b = bus();
    w(&mut b, D + 8, 7);
    w(&mut b, R + 0xe8, GATE);
    assert_eq!(r(&mut b, D + 44), 0);
    w(&mut b, D + 8, 0xfabc);
    w(&mut b, D + 24, 0x123f);
    assert_eq!(r(&mut b, D + 32), 0x01230abc);
    b.sync(mimop::time::Tick(1));
    assert_eq!(r(&mut b, D + 44), 0xabc);
    assert_eq!(r(&mut b, D + 48), 0x123);
    w(&mut b, D + 40, 0x5678);
    assert_eq!(r(&mut b, D + 36), 0x56007800);
    w(&mut b, D + 36, 0x3210fed0);
    assert_eq!(r(&mut b, D + 16), 0xfe);
    assert_eq!(r(&mut b, D + 28), 0x32);
    w(&mut b, D + 16, 0x45);
    w(&mut b, D + 28, 0x67);
    w(&mut b, D + 44, 1);
    b.sync(mimop::time::Tick(2));
    assert_eq!(r(&mut b, D + 44), 0x450);
    assert_eq!(r(&mut b, D + 48), 0x670);
    w(&mut b, R + 0xe8, 0);
    assert_eq!(r(&mut b, D + 44), 0);
    w(&mut b, R + 0xe8, GATE);
    assert_eq!(r(&mut b, D + 44), 0x450);
    w(&mut b, R + 0x90, GATE);
    w(&mut b, D + 8, 7);
    w(&mut b, R + 0x90, 0);
    assert_eq!(r(&mut b, D + 32), 0);
    assert_eq!(r(&mut b, D + 44), 0);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn independent_software_triggers_survive_restore() {
    let mut s = program(&[0xe7fe]);
    for (a, v) in [
        (R + 0xe8, GATE),
        (D + 60, 0x30001),
        (D, 0x30003),
        (D + 60, 0),
        (D + 32, 0x1230456),
        (D + 4, 2),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    let bytes = s.save_state().unwrap();
    s.restore_state(&bytes).unwrap();
    let b = s.bus_mut();
    assert_eq!(r(b, D + 60), 0x30001);
    assert_eq!(r(b, D + 4), 2);
    b.sync(mimop::time::Tick(1));
    assert_eq!(r(b, D + 4), 0);
    assert_eq!(r(b, D + 44), 0);
    assert_eq!(r(b, D + 48), 0x123);
    w(b, D + 4, 1);
    b.sync(mimop::time::Tick(2));
    assert_eq!(r(b, D + 44), 0x456);
}

// RM0433 §§26.4.12, 26.7.14–20, DS12110 tTRIM.
#[test]
fn trim_and_sample_time_handshakes() {
    use mimop::time::Tick;
    let mut b = bus();
    w(&mut b, R + 0xe8, GATE);
    assert_eq!(r(&mut b, D + 56), 0x100010);
    w(&mut b, D, 1 << 14);
    w(&mut b, D + 56, 15);
    b.sync(Tick(3200));
    assert_eq!(r(&mut b, D + 52), 0);
    w(&mut b, D + 56, 16);
    b.sync(Tick(6399));
    assert_eq!(r(&mut b, D + 52), 0);
    b.sync(Tick(6400));
    assert_eq!(r(&mut b, D + 52), 1 << 14);
    w(&mut b, D, 0);
    w(&mut b, R + 0x74, 1);
    w(&mut b, D + 64, 29);
    w(&mut b, D + 60, 4);
    w(&mut b, D, 1);
    w(&mut b, D + 64, 77);
    assert_eq!(r(&mut b, D + 64), 29);
    assert_eq!(r(&mut b, D + 52), 1 << 15);
    b.sync(Tick(12400));
    assert_eq!(r(&mut b, D + 52), 0);
    w(&mut b, D + 64, 0xffff);
    assert_eq!(r(&mut b, D + 64), 1023);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §26.4 and table 229. TIM6 triggers channel 1, with a three-PCLK transfer.
#[test]
fn timer_trigger_uses_dac_clock_and_survives_restore() {
    use mimop::time::Tick;
    let mut s = program(&[0xe7fe]);
    for (a, v) in [
        (R + 0xe8, GATE | 16),
        (D, 3 | 5 << 2),
        (D + 8, 1234),
        (0x40001004, 32),
        (0x4000102c, 9),
        (0x40001000, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(11));
    let saved = s.save_state().unwrap();
    s.restore_state(&saved).unwrap();
    s.run_until(Tick(12));
    assert_eq!(s.cpu_read32(D + 44), Ok(0));
    s.run_until(Tick(13));
    assert_eq!(s.cpu_read32(D + 44), Ok(1234));
    assert_eq!(s.halt_reason(), None);
}

// RM0433 §37.3.19 and table 229. The master updates DAC2 on the second rollover.
#[test]
fn hrtim_repetition_triggers_selected_dac_only() {
    use mimop::time::Tick;
    let mut b = bus();
    let h = 0x40017400;
    for (a, v) in [
        (R + 0xe8, GATE),
        (R + 0xf0, 1 << 29),
        (D, 39 | (43 << 16)),
        (D + 8, 123),
        (D + 20, 456),
        (h + 20, 10),
        (h + 24, 1),
        (h, (1 << 29) | (2 << 25) | (1 << 16) | 13),
    ] {
        w(&mut b, a, v);
    }
    b.sync(Tick(22));
    assert_eq!(r(&mut b, D + 48), 0);
    b.sync(Tick(23));
    assert_eq!(r(&mut b, D + 44), 0);
    assert_eq!(r(&mut b, D + 48), 456);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §§26.4.9–10, figures 211–213. Both generators use the same SW edge.
#[test]
fn dual_wave_generators_advance_on_triggers() {
    use mimop::time::Tick;
    let mut b = bus();
    w(&mut b, R + 0xe8, GATE);
    w(&mut b, D, 0x0b43_0183);
    w(&mut b, D + 32, 100);
    for (i, level) in [1, 2, 3, 2, 1, 0, 1].into_iter().enumerate() {
        w(&mut b, D + 4, 3);
        b.sync(Tick(3 * i as u64 + 2));
        if i == 0 {
            assert_eq!(r(&mut b, D + 44), 0);
        }
        b.sync(Tick(3 * i as u64 + 3));
        assert_eq!(r(&mut b, D + 44), 100 + level);
        if i == 0 {
            assert_eq!(r(&mut b, D + 48), 0xaaa);
        }
    }
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 table 229 and §26.4.7. EXTI9 follows the mux even with IMR clear.
#[test]
fn exti9_dac() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    w(&mut b, R + 0xe8, GATE);
    w(&mut b, R + 0xe0, 1);
    w(&mut b, 0x58020000, 0);
    w(&mut b, D, 55);
    w(&mut b, D + 8, 777);
    b.gpio_mut(PortId::A).set_external(9, Some(true));
    b.sync(mimop::time::Tick(3));
    assert_eq!(r(&mut b, D + 44), 777);
}

// RM0433 §26.4.8. The first trigger converts preloaded data, the next needs DMA.
#[test]
fn dma_or_underrun() {
    use mimop::time::Tick;
    for dma in [false, true] {
        let mut b = bus();
        w(&mut b, R + 0xe8, GATE | 16);
        w(&mut b, D, 0x3017);
        w(&mut b, D + 8, 111);
        if dma {
            for (a, v) in [
                (R + 0xd8, 1),
                (0x38000000, 222),
                (0x40020800, 67),
                (0x40020014, 1),
                (0x40020018, D + 8),
                (0x4002001c, 0x38000000),
                (0x40020010, 0x5041),
            ] {
                w(&mut b, a, v);
            }
        }
        for (a, v) in [(0x40001004, 32), (0x4000102c, 9), (0x40001000, 1)] {
            w(&mut b, a, v);
        }
        b.sync(Tick(13));
        assert_eq!(r(&mut b, D + 44), 111);
        b.sync(Tick(23));
        assert_eq!(r(&mut b, D + 44), if dma { 222 } else { 111 });
        assert_eq!(r(&mut b, D + 52), if dma { 0 } else { 1 << 13 });
        w(&mut b, D + 52, 1 << 13);
        assert_eq!(r(&mut b, D + 52), 0);
        assert_eq!(b.take_unsupported(), None);
    }
}

// RM0433 §26, Sample and hold mode requires dac_hold_ck.
#[test]
fn dac_sample_hold_without_lsi() {
    let mut b = bus();
    w(&mut b, R + 0xe8, GATE);
    w(&mut b, D + 60, 4);
    w(&mut b, D, 1);
    assert!(b.take_unsupported().unwrap().contains("LSI"));
}
