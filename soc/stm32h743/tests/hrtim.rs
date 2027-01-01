mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};

const H: u32 = 0x4001_7400;
const A: u32 = H + 128;

// RM0433 §§37.3 and 37.5.1–36. CKPSC=5 counts every kernel clock.
// Master compare drives A1. A CMP1 captures A's count and resets A1.
#[test]
fn compare_crossbar_capture_and_irq() {
    let mut b = bus();
    w(&mut b, R + 0xf0, 1 << 29);
    assert_eq!(r(&mut b, H + 20), 0xffdf);
    for (a, v) in [
        (H + 20, 16),
        (H + 28, 4),
        (H + 12, 1),
        (A, 13),
        (A + 20, 12),
        (A + 28, 7),
        (A + 0x3c, 256),
        (A + 0x40, 8),
        (A + 0x5c, 1 << 14),
        (A + 12, 128),
        (H, 0x3000d),
    ] {
        w(&mut b, a, v);
    }
    assert_eq!(b.next_event(), Some(Tick(4)));
    b.sync(Tick(4));
    assert!(b.irq_line(103));
    assert_ne!(r(&mut b, A + 4) & 512, 0);
    w(&mut b, H + 8, 1);
    assert!(!b.irq_line(103));
    b.sync(Tick(7));
    assert_eq!(r(&mut b, A + 48), 7);
    assert!(b.irq_line(104));
    assert_ne!(r(&mut b, A + 4) & 1024, 0);
    w(&mut b, R + 0x98, 1 << 29);
    assert!(!b.irq_line(104));
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §37.5.12. CKPSC=6 and 7 retain their fractional clock across snapshots.
#[test]
fn resume_six_running_counters() {
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(R + 0xf0, 1 << 29).unwrap();
    for i in 0..6 {
        let base = H + 128 * i;
        s.cpu_write32(base + 20, 11 + i).unwrap();
        s.cpu_write32(base + 28, 3 + i).unwrap();
        s.cpu_write32(base, 13 + i % 3).unwrap();
    }
    s.cpu_write32(H, 0x3f000d).unwrap();
    s.run_until(Tick(3));
    let mut copy = program(&[0xe7fe]);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 197u32;
    let mut end = 3;
    for _ in 0..12 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        end += 1 + u64::from(seed % 37);
        s.run_until(Tick(end));
        while copy.current_tick() < Tick(end) {
            assert!(copy.step_one());
        }
        assert_eq!(s.snapshot(), copy.snapshot());
    }
    assert!(s.save_state().unwrap() == copy.save_state().unwrap());
}

// RM0433 table 125 and §37.5.4. Sticky MCMP1 does not suppress the next pulse.
#[test]
fn master_compare_requests_dma_twice() {
    let mut s = program(&[0xe7fe]);
    let stream = 0x4002_0010;
    let mem = 0x2400_0000;
    for (a, v) in [
        (R + 0xd8, 1),
        (R + 0xf0, 1 << 29),
        (0x4002_0800, 95),
        (H + 20, 16),
        (H + 28, 5),
        (H + 12, 1 << 16),
        (stream + 4, 2),
        (stream + 8, H + 28),
        (stream + 12, mem),
        (stream, 0x5411),
        (H, 0x1000d),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(23));
    assert_eq!(s.cpu_read32(stream + 4), Ok(0));
    assert_eq!(s.cpu_read32(mem), Ok(5));
    assert_eq!(s.cpu_read32(mem + 4), Ok(5));
}

// RM0433 §§37.5.26, 37.5.37, 37.5.44. PC6/7 AF1 carry CHA1/2.
#[test]
fn complementary_pads_wait_for_positive_deadtime() {
    let mut b = bus();
    const C: u32 = 0x5802_0800;
    for (a, v) in [
        (R + 0xe0, 4),
        (C, 0xa000),
        (C + 32, 0x11000000),
        (R + 0xf0, 1 << 29),
        (A, 13),
        (A + 20, 16),
        (A + 28, 4),
        (A + 36, 10),
        (A + 0x38, 0x30c02),
        (A + 0x64, 256),
        (A + 0x3c, 8),
        (A + 0x40, 16),
        (H + 0x394, 3),
        (H, 0x20005),
    ] {
        w(&mut b, a, v);
    }
    for (t, level) in [(4, 0), (5, 0), (6, 1), (10, 0), (12, 0), (13, 2)] {
        b.sync(Tick(t));
        assert_eq!(r(&mut b, C + 16) >> 6 & 3, level, "tick {t}");
    }
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §37.3, Table 310. E CMP3 is A's TIMEVNT8. A shared source toggles once.
#[test]
fn adjacent_compare_toggles_enabled_destination() {
    let mut b = bus();
    let e = H + 5 * 128;
    for (addr, value) in [
        (R + 0xf0, 1 << 29),
        (A, 13),
        (A + 0x3c, 1 << 19),
        (A + 0x40, 1 << 19),
        (e, 13),
        (e + 20, 12),
        (e + 40, 4),
        (H, 0x20000d),
    ] {
        w(&mut b, addr, value);
    }
    b.sync(Tick(4));
    assert_eq!(r(&mut b, A + 4) & (1 << 20), 0);
    w(&mut b, H, 0x22000d);
    b.sync(Tick(16));
    assert_ne!(r(&mut b, A + 4) & (1 << 20), 0);
    b.sync(Tick(28));
    assert_eq!(r(&mut b, A + 4) & (1 << 20), 0);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §37.5.1. A stopped master can switch from fHRCK/4 to fHRCK.
#[test]
fn restart_with_faster_prescaler() {
    let mut b = bus();
    w(&mut b, R + 0xf0, 1 << 29);
    w(&mut b, H + 28, 3);
    w(&mut b, H, 0x1000f);
    b.sync(Tick(3));
    w(&mut b, H, 15);
    w(&mut b, H, 13);
    w(&mut b, H, 0x1000d);
    assert_eq!(b.next_event(), Some(Tick(6)));
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §37.3.21 Fig. 334 and §§37.5.60–62. With PREEN clear, each
// write takes effect immediately, crossing the gap between CMP1 and CMP2.
#[test]
fn sparse_burst_resumes_and_restarts_on_mask_write() {
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(R + 0xf0, 1 << 29).unwrap();
    s.cpu_write32(H + 0x3d8, 1 << 4).unwrap();
    s.cpu_write32(H + 0x3dc, 0xc0).unwrap();
    s.cpu_write32(H + 0x3ec, 1 << 19).unwrap();
    let data = H + 0x3f0;
    s.cpu_write32(data, 37).unwrap();
    assert_eq!(s.cpu_read32(H + 20), Ok(37));
    s.cpu_write32(data, 7).unwrap();
    let mut copy = program(&[0xe7fe]);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    for sys in [&mut s, &mut copy] {
        sys.cpu_write32(data, 11).unwrap();
        sys.cpu_write32(data, 2).unwrap();
        assert_eq!(sys.cpu_read32(A + 28), Ok(7));
        assert_eq!(sys.cpu_read32(A + 36), Ok(11));
        assert_eq!(sys.cpu_read32(H + 0x2e4), Ok(2));
        sys.cpu_write32(data, 41).unwrap();
        assert_eq!(sys.cpu_read32(H + 20), Ok(41));
        sys.cpu_write32(H + 0x3e4, 0).unwrap();
        sys.cpu_write32(data, 43).unwrap();
        assert_eq!(sys.cpu_read32(H + 20), Ok(43));
    }
}

// RM0433 §37.3.21. A fixed DMA destination advances the internal pointer.
#[test]
fn master_dma_writes_two_burst_destinations() {
    let mut s = program(&[0xe7fe]);
    let stream = 0x4002_0010;
    let mem = 0x2400_0000;
    for (a, v) in [
        (R + 0xd8, 1),
        (R + 0xf0, 1 << 29),
        (0x4002_0800, 95),
        (H + 20, 16),
        (H + 28, 5),
        (H + 12, 1 << 16),
        (H + 0x3dc, 0xc0),
        (mem, 7),
        (mem + 4, 11),
        (stream + 4, 2),
        (stream + 8, H + 0x3f0),
        (stream + 12, mem),
        (stream, 0x5451),
        (H, 0x1000d),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(6));
    assert_eq!(s.cpu_read32(stream + 4), Ok(0));
    assert_eq!(s.cpu_read32(A + 28), Ok(7));
    assert_eq!(s.cpu_read32(A + 36), Ok(11));
}

// RM0433 §§37.3.14, 37.5.34, 37.5.37. CARDTY=0 leaves only the
// starting pulse. The chopper uses fHRTIM even with CKPSC=7.
#[test]
fn chopper_start_pulse_before_polarity_survives_restore() {
    let mut s = program(&[0xe7fe]);
    for (a, v) in [
        (R + 0xf0, 1 << 29),
        (A, 15),
        (A + 20, 24),
        (A + 28, 3),
        (A + 36, 16),
        (A + 0x58, 0x8f),
        (A + 0x64, 0x420040),
        (A + 0x3c, 8),
        (A + 0x40, 16),
        (A + 0x44, 8),
        (A + 0x48, 16),
        (H + 0x394, 3),
        (H, 0x20005),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(19));
    assert_eq!(s.cpu_read32(A + 4).unwrap() >> 18 & 3, 1);
    let mut fast = program(&[0xe7fe]);
    fast.restore_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 35u32;
    for tick in 20..=239 {
        assert!(s.step_one());
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        if seed % 5 == 0 || matches!(tick % 96, 11 | 12 | 43 | 44 | 64) {
            fast.run_until(Tick(tick));
            for sys in [&mut s, &mut fast] {
                let level = sys.cpu_read32(A + 4).unwrap() >> 18 & 3;
                assert_eq!(
                    level,
                    if (12..44).contains(&(tick % 96)) {
                        1
                    } else {
                        2
                    },
                    "tick {tick}"
                );
            }
        }
    }
}

// RM0433 §§37.3.15, 37.5.38, 37.5.58. FLT1 on PA15 is qualified
// independently of the timer prescaler. Short pulses do not trip the latch.
#[test]
fn filtered_fault_is_latched_until_rearmed() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    let pa = 0x58020000;
    for (a, v) in [
        (R + 0xe0, 1),
        (pa, 2 << 30),
        (pa + 36, 2 << 28),
        (R + 0xf0, 1 << 29),
        (A + 0x64, 0x20),
        (A + 0x68, 0x80000001),
        (A + 0x68, 0),
        (A + 0x3c, 1),
        (H + 0x394, 1),
        (H + 0x390, 1),
        (H + 0x3d0, 0x93),
        (H + 0x3d0, 0),
    ] {
        w(&mut b, a, v);
    }
    assert_eq!(r(&mut b, A + 0x68), 0x80000001);
    assert_eq!(r(&mut b, H + 0x3d0), 0x93);
    b.gpio_mut(PortId::A).set_external(15, Some(true));
    b.sync(Tick(3));
    b.gpio_mut(PortId::A).set_external(15, Some(false));
    b.sync(Tick(5));
    assert!(!b.irq_line(109));
    b.gpio_mut(PortId::A).set_external(15, Some(true));
    b.sync(Tick(8));
    assert_eq!(r(&mut b, H + 0x394), 1);
    b.sync(Tick(9));
    assert!(b.irq_line(109));
    assert_eq!(r(&mut b, H + 0x39c), 1);
    w(&mut b, H + 0x394, 1);
    assert_eq!(r(&mut b, H + 0x394), 0);
    b.gpio_mut(PortId::A).set_external(15, Some(false));
    b.sync(Tick(13));
    assert_eq!(r(&mut b, H + 0x39c), 1);
    w(&mut b, H + 0x38c, 1);
    w(&mut b, H + 0x394, 1);
    assert!(!b.irq_line(109));
    assert_eq!(r(&mut b, H + 0x394), 1);
    assert_eq!(r(&mut b, H + 0x39c), 0);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §§37.5.38, 37.5.44, 37.5.59 and STM32_open_pin_data
// STM32H743ZITx / STM32H753ZITx. PG6, PG7 and PG10 use AF2.
#[test]
fn timer_e_and_fault_five_on_port_g() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    let pg = 0x5802_1800;
    let e = H + 5 * 128;
    for (a, v) in [
        (R + 0xe0, 1 << 6),
        (pg, 0x20a000),
        (pg + 32, 0x22000000),
        (pg + 36, 2 << 8),
        (R + 0xf0, 1 << 29),
        (e + 0x64, 0x200020),
        (e + 0x68, 16),
        (e + 0x3c, 1),
        (e + 0x44, 1),
        (H + 0x394, 0x300),
        (H + 0x3d4, 3),
    ] {
        w(&mut b, a, v);
    }
    assert_eq!(r(&mut b, pg + 16) & 0xc0, 0xc0);
    b.gpio_mut(PortId::G).set_external(10, Some(true));
    assert_eq!(r(&mut b, H + 0x388) & 16, 16);
    assert_eq!(r(&mut b, pg + 16) & 0xc0, 0);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §§37.3.7–8, 37.5.35, 37.5.53. PB4 AF3 is EEV6.
// Four samples qualify the edge. A latches it until CMP1, B captures immediately.
#[test]
fn filtered_event_capture_with_local_blanking() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    b.gpio_mut(PortId::B).set_external(4, Some(false));
    let pb = 0x5802_0400;
    for (a, v) in [
        (R + 0xe0, 2),
        (pb, 2 << 8),
        (pb + 32, 3 << 16),
        (R + 0xf0, 1 << 29),
        (H + 0x3b4, 8),
        (H + 0x3b8, 2),
        (A, 13),
        (A + 28, 10),
        (A + 0x50, 3),
        (A + 0x5c, 128),
        (A + 128, 13),
        (A + 128 + 0x5c, 128),
        (H, 0x60005),
    ] {
        w(&mut b, a, v);
    }
    b.gpio_mut(PortId::B).set_external(4, Some(true));
    b.sync(Tick(2));
    b.gpio_mut(PortId::B).set_external(4, Some(false));
    b.sync(Tick(4));
    b.gpio_mut(PortId::B).set_external(4, Some(true));
    b.sync(Tick(9));
    assert_eq!(r(&mut b, A + 128 + 48), 8);
    assert_eq!(r(&mut b, A + 48), 0);
    b.sync(Tick(10));
    assert_eq!(r(&mut b, A + 48), 10);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 table 312 and §§37.5.27–28, 37.5.51. PC10 and PC12 on AF2.
#[test]
fn fast_external_set_and_reset() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    let pc = 0x5802_0800;
    for (a, v) in [
        (R + 0xe0, 4),
        (pc, 0x2200000),
        (pc + 36, 0x20200),
        (R + 0xf0, 1 << 29),
        (H + 0x3b0, 8 | 8 << 6),
        (H + 0x3b0, 40 | 40 << 6),
        (A, 13),
        (A + 0x3c, 1 << 21),
        (A + 0x40, 1 << 22),
        (H, 0x20005),
    ] {
        w(&mut b, a, v);
    }
    for (pin, high) in [(10, true), (12, false)] {
        b.gpio_mut(PortId::C).set_external(pin, Some(true));
        assert_eq!(r(&mut b, A + 4) & (1 << 20) != 0, high);
    }
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §37.3.8, table 315. A missing edge times out at CMP2.
// An edge in the next window suppresses the timeout.
#[test]
fn window_timeout_only_when_no_event() {
    use mimop_stm32h743::gpio::PortId;
    let mut b = bus();
    b.gpio_mut(PortId::B).set_external(4, Some(false));
    let pb = 0x5802_0400;
    for (a, v) in [
        (R + 0xe0, 2),
        (pb, 2 << 8),
        (pb + 32, 3 << 16),
        (R + 0xf0, 1 << 29),
        (H + 0x3b4, 8),
        (A, 13),
        (A + 20, 16),
        (A + 36, 10),
        (A + 0x50, 26),
        (A + 0x5c, 128),
        (H, 0x20005),
    ] {
        w(&mut b, a, v);
    }
    b.sync(Tick(10));
    assert_eq!(r(&mut b, A + 48), 10);
    b.sync(Tick(19));
    b.gpio_mut(PortId::B).set_external(4, Some(true));
    b.sync(Tick(26));
    assert_eq!(r(&mut b, A + 48), 3);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §§37.3.7, 37.5.53 and table 313. Restore while the filter is sampling.
#[test]
fn synchronized_eev_survives_restore() {
    use mimop_stm32h743::gpio::PortId;
    let mut s = program(&[0xe7fe]);
    s.bus_mut().gpio_mut(PortId::B).set_external(4, Some(false));
    for (a, v) in [
        (R + 0xe0, 2),
        (0x58020400, 2 << 8),
        (0x58020420, 3 << 16),
        (R + 0xf0, 1 << 29),
        (H + 0x3b4, 8),
        (H + 0x3b8, 3),
        (A, 13),
        (A + 0x3c, 1 << 26),
        (H, 0x20005),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.bus_mut().gpio_mut(PortId::B).set_external(4, Some(true));
    s.run_until(Tick(3));
    let mut copy = program(&[0xe7fe]);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    for end in [12, 14, 30] {
        s.run_until(Tick(end));
        while copy.current_tick() < s.current_tick() {
            assert!(copy.step_one());
        }
        for sys in [&mut s, &mut copy] {
            assert_eq!(sys.cpu_read32(A + 4).unwrap() & (1 << 20) != 0, end >= 14);
        }
        assert!(s.save_state().unwrap() == copy.save_state().unwrap());
    }
}

// RM0433 §37.3.13, §§37.5.47–50. Count CMP+1 idle and PER+1 total
// clocks. A trigger during the run part of a single shot is discarded.
#[test]
fn burst_holds_a_in_reset_and_ignores_retrigger() {
    let mut b = bus();
    for (a, v) in [
        (R + 0xf0, 1 << 29),
        (A, 13),
        (A + 0x64, 4),
        (A + 0x3c, 1),
        (H + 0x394, 1),
        (H, 0x20005),
        (H + 0x390, 1 << 17),
        (H + 0x3ac, 7),
        (H + 0x3a8, 2),
        (H + 0x3a0, 0x20029),
        (H + 0x3a4, 1),
    ] {
        w(&mut b, a, v);
    }
    assert_eq!(r(&mut b, H + 0x3a0), 0x80020029);
    assert_eq!(r(&mut b, H + 0x3a4), 0);
    assert_eq!(r(&mut b, A + 4) & (1 << 18), 0);
    b.sync(Tick(3));
    assert_eq!(r(&mut b, A + 16), 0);
    b.sync(Tick(5));
    assert_eq!(r(&mut b, A + 16), 2);
    w(&mut b, A + 0x3c, 1);
    assert_ne!(r(&mut b, A + 4) & (1 << 18), 0);
    w(&mut b, H + 0x3a4, 1);
    b.sync(Tick(8));
    assert_eq!(r(&mut b, A + 16), 5);
    assert!(b.irq_line(109));
    assert_eq!(r(&mut b, H + 0x3a0), 0x20029);
    w(&mut b, H + 0x38c, 1 << 17);
    assert!(!b.irq_line(109));
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §§37.3.13, 37.5.48. Master compare starts a continuous burst.
// The master period clocks it. A period write waits for a compare write.
#[test]
fn master_clocked_burst_preload() {
    let mut b = bus();
    for (a, v) in [
        (R + 0xf0, 1 << 29),
        (H + 20, 8),
        (H + 28, 4),
        (A, 13),
        (H + 0x3a0, 0x20402),
        (H + 0x3ac, 3),
        (H + 0x3a8, 0),
        (H + 0x3a4, 8),
        (H, 0x3000d),
        (H + 0x3a0, 0x20403),
    ] {
        w(&mut b, a, v);
    }
    b.sync(Tick(5));
    assert_eq!(r(&mut b, A + 16), 0);
    b.sync(Tick(10));
    assert_eq!(r(&mut b, A + 16), 2);
    w(&mut b, H + 0x3ac, 2);
    b.sync(Tick(65));
    assert_eq!(r(&mut b, A + 16), 0);
    w(&mut b, H + 0x3a8, 0);
    b.sync(Tick(121));
    assert_eq!(r(&mut b, A + 16), 0);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §37.3.13. EEV7 can trigger on the following A period, even
// when the trigger is enabled after the edge. Preserve the pending event.
#[test]
fn burst_after_external_event_restores_mid_period() {
    use mimop_stm32h743::gpio::PortId;
    let mut s = program(&[0xe7fe]);
    s.bus_mut().gpio_mut(PortId::B).set_external(5, Some(false));
    for (a, v) in [
        (R + 0xe0, 2),
        (0x58020400, 2 << 10),
        (0x58020420, 3 << 20),
        (R + 0xf0, 1 << 29),
        (H + 0x3b4, 8 << 6),
        (A, 13),
        (A + 20, 16),
        (H, 0x20005),
        (H + 0x3ac, 9),
        (H + 0x3a8, 3),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(3));
    s.bus_mut().gpio_mut(PortId::B).set_external(5, Some(true));
    s.cpu_write32(H + 0x3a4, 1 << 27).unwrap();
    s.cpu_write32(H + 0x3a0, 0x20069).unwrap();
    s.run_until(Tick(7));
    let mut copy = program(&[0xe7fe]);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    let mut seed = 31u32;
    let mut end = 7;
    while end < 64 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        end += u64::from(seed % 5) + 1;
        s.run_until(Tick(end));
        while copy.current_tick() < s.current_tick() {
            assert!(copy.step_one());
        }
        let t = s.current_tick().0;
        for sys in [&mut s, &mut copy] {
            assert_eq!(
                sys.cpu_read32(H + 0x3a0).unwrap() >> 31,
                u32::from((16..36).contains(&t))
            );
        }
        assert_eq!(s.snapshot(), copy.snapshot());
    }
    assert!(s.save_state().unwrap() == copy.save_state().unwrap());
}

// RM0433 §§37.3.13, 37.5.20. CMP1CxR addresses REP and CMP1 together.
#[test]
fn compound_compare_aliases_both_registers() {
    let mut b = bus();
    w(&mut b, R + 0xf0, 1 << 29);
    for unit in 1..=5 {
        let t = H + 128 * unit;
        w(&mut b, t + 32, 0xff45000a);
        assert_eq!(r(&mut b, t + 24), 0x45);
        assert_eq!(r(&mut b, t + 28), 10);
        w(&mut b, t + 24, 2);
        w(&mut b, t + 28, 0);
        assert_eq!(r(&mut b, t + 32), 2 << 16);
    }
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §§37.5.27, 37.5.35–36, 37.5.40. A software update can
// both set an output and capture CNT in the selected unit.
#[test]
fn update_drives_capture_and_output() {
    let mut b = bus();
    for (a, v) in [
        (R + 0xf0, 1 << 29),
        (A, 13),
        (A + 0x3c, 1 << 31),
        (A + 0x5c, 2),
        (A + 0x60, 2),
        (H, 0x20005),
    ] {
        w(&mut b, a, v);
    }
    b.sync(Tick(7));
    w(&mut b, H + 0x384, 2);
    assert_eq!(r(&mut b, A + 48), 7);
    assert_eq!(r(&mut b, A + 52), 7);
    assert_ne!(r(&mut b, A + 4) & (1 << 20), 0);
    assert_eq!(b.take_unsupported(), None);
}
