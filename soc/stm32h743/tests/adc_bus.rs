use mimop::state::SaveState;
use mimop_stm32h743::{
    adc::Pad, gpio::PortId, sleep::PowerState, system::Stm32h743System as System,
};
mod common;
use common::*;
use mimop::time::Tick;
const A: u32 = 0x40022000;
const C: u32 = 0x58026000;
const ON: u32 = 1 << 28 | 3 << 8;
fn ready(b: &mut Bus, a: u32, mode: u32) {
    w(b, R + 0xd8, 33);
    w(b, R + 0xe0, 1 << 24 | 1 << 21);
    w(b, (a & !1023) + 0x308, 1 << 16);
    w(b, a + 8, ON);
    b.sync(Tick(640));
    assert_ne!(r(b, a) & 4096, 0);
    w(b, a + 12, 1 << 31 | mode);
    w(b, a + 28, 1);
    w(b, a + 8, ON | 1);
    b.sync(Tick(660));
    assert_eq!(r(b, a) & 1, 1);
}

#[test]
fn clocks_irq_and_reset() {
    for (a, irq, rst, bit) in [
        (A, 18, 128, 32),
        (A + 256, 18, 128, 32),
        (C, 127, 136, 1 << 24),
    ] {
        let mut b = bus();
        assert_eq!(r(&mut b, a + 8), 0);
        ready(&mut b, a, 0);
        w(&mut b, a + 4, 4);
        w(&mut b, a + 8, ON | 5);
        b.sync(Tick(683));
        assert!(!b.irq_line(irq));
        b.sync(Tick(684));
        assert!(b.irq_line(irq));
        r(&mut b, a + 64);
        assert!(!b.irq_line(irq));
        w(&mut b, R + rst, bit);
        w(&mut b, R + rst, 0);
        assert_eq!(r(&mut b, a + 8), 1 << 29);
        assert!(b.read16(&(), a + 66).is_err());
        assert_eq!(b.take_unsupported(), None);
    }
}

#[test]
fn one_shot_and_circular_requests_on_both_muxes() {
    for (a, id, d, m) in [
        (A, 9, 0x40020010, 0x40020800),
        (A + 256, 10, 0x40020010, 0x40020800),
        (C, 115, 0x40020010, 0x40020800),
        (C, 17, 0x58025408, 0x58025800),
    ] {
        for circular in [false, true] {
            let mut b = bus();
            ready(&mut b, a, 8193);
            w(&mut b, m, id);
            w(&mut b, d + 4, 2);
            w(&mut b, d + 8, a + 64);
            w(&mut b, d + 12, 0x38000000);
            w(
                &mut b,
                d,
                if id == 17 {
                    0xa01 | (circular as u32) << 5
                } else {
                    0x5001 | (circular as u32) << 8
                },
            );
            w(&mut b, a + 8, ON | 5);
            b.sync(Tick(800));
            assert_eq!(b.take_unsupported(), None);
            assert_eq!(r(&mut b, d + 4) > 0, circular);
            assert_eq!(b.next_event().is_some(), circular);
        }
    }
}

#[test]
fn tim2_reset_trgo_on_ug() {
    let mut b = bus();
    ready(&mut b, A, 11 << 5 | 1 << 10);
    w(&mut b, R + 0xe8, 1);
    w(&mut b, A + 8, ON | 5);
    assert_eq!(b.next_event(), None);
    w(&mut b, 0x40000014, 1);
    b.sync(Tick(684));
    assert_ne!(r(&mut b, A) & 4, 0);
}

#[test]
fn pads_survive_reset() {
    let mut s = program(&[0xe7fe]);
    s.set_adc_pad(Pad::Pc2C, Some(1650)).unwrap();
    assert!(s.set_adc_pad(Pad::Pc2C, Some(3301)).is_err());
    s.reset().unwrap();
    assert_eq!(s.adc_pad(Pad::Pc2C), Some(1650));
    let b = s.bus_mut();
    ready(b, A, 0);
    w(b, A + 28, 1 << 12);
    w(b, A + 48, 12 << 6);
    w(b, A + 8, ON | 5);
    b.sync(Tick(684));
    assert_eq!(r(b, A + 64), 32768);
}

fn powered() -> System {
    let mut s = program(&[0xe7fe, 0xbf30, 0xe7fe]);
    for (reg, v) in [
        (R + 0xd8, 32),
        (R + 0xe0, 1 << 24 | 1 << 21),
        (A + 0x308, 1 << 16),
        (C + 0x308, 1 << 16),
        (A + 8, ON),
        (C + 8, ON),
        (A + 28, 1),
        (C + 28, 1),
    ] {
        s.cpu_write32(reg, v).unwrap();
    }
    s
}
fn enabled() -> System {
    let mut s = powered();
    s.run_until(Tick(640));
    for a in [A, C] {
        s.cpu_write32(a + 8, ON | 1).unwrap()
    }
    s.run_until(Tick(660));
    s
}

#[test]
fn sleep_and_stop() {
    for (deep, run, amen, lp) in [
        (false, false, false, false),
        (false, false, false, true),
        (true, false, true, true),
        (true, true, false, true),
        (true, true, true, true),
    ] {
        let mut s = enabled();
        for (reg, v) in [
            (R + 0x100, (lp as u32) << 5),
            (R + 0x108, (lp as u32) << 24),
            (R + 0xa8, (amen as u32) << 24),
            (P + 16, (run as u32) << 11),
            (0xe000ed10, (deep as u32) << 2),
            (A + 8, ON | 5),
            (C + 8, ON | 5),
        ] {
            s.cpu_write32(reg, v).unwrap();
        }
        s.cpu_mut().set_pc(0x08000102);
        s.run_until(Tick(800));
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        let mut copy = s.fork().unwrap();
        assert_eq!(
            copy.snapshot().power,
            if run {
                PowerState::StopRunD3
            } else if deep {
                PowerState::Stop
            } else {
                PowerState::Sleep
            }
        );
        assert_eq!(copy.cpu_read32(A).unwrap() & 4 != 0, !deep && lp);
        assert_eq!(
            copy.cpu_read32(C).unwrap() & 4 != 0,
            if deep { run && amen } else { lp }
        );
    }
}

#[test]
fn idle_wfi() {
    let mut s = program(&[0xbf30]);
    s.run_until(Tick(50000));
    assert_eq!(s.bus().next_event(), None);
    assert!(s.sleep_ff_ticks() > 49990);
}

#[test]
fn phases_and_peek() {
    let mut s = powered();
    s.set_adc_pad(Pad::Pa0C, Some(3300)).unwrap();
    for (t, cmd, end) in [
        (12, 0, 640),
        (700, 1 << 31, 3200),
        (3205, 1, 3220),
        (3221, 5, 3224),
        (3225, 0, 3227),
        (3228, 0, 3244),
    ] {
        if cmd != 0 {
            s.cpu_write32(A + 8, ON | cmd).unwrap()
        }
        s.run_until(Tick(t));
        let bytes = s.save_state().unwrap();
        let mut restored = powered();
        restored.restore_state(&bytes).unwrap();
        let mut copy = s.fork().unwrap();
        s.run_until(Tick(end));
        copy.run_until(Tick(end));
        restored.run_until(Tick(end));
        assert!(copy.save_state().unwrap() == s.save_state().unwrap());
        assert!(restored.save_state().unwrap() == s.save_state().unwrap());
    }
    assert_eq!(s.peek(A + 64, 4), Some(65535));
    assert_ne!(s.peek(A, 4).unwrap() & 4, 0);
    assert_eq!(s.cpu_read32(A + 64), Ok(65535));
    assert_eq!(s.peek(A, 4).unwrap() & 4, 0);
    s.reset().unwrap();
    s.run_until(Tick(4000));
    s.cpu_write32(R + 0xd8, 32).unwrap();
    assert_eq!(s.cpu_read32(A + 8), Ok(1 << 29));
    assert_eq!(s.adc_pad(Pad::Pa0C), Some(3300));
}

#[test]
fn exticr_selects_trigger_pads() {
    let mut b = bus();
    ready(&mut b, A, 6 << 5 | 1 << 10);
    w(&mut b, R + 0xf4, 2);
    w(&mut b, R + 0xe0, 3);
    w(&mut b, 0x58020000, 0);
    w(&mut b, 0x58020400, 0);
    w(&mut b, 0x58000410, 1 << 12);
    w(&mut b, 0x58000414, 1 << 12);
    w(&mut b, A + 0x4c, 6 << 2 | 1 << 7);
    w(&mut b, A + 8, ON | 5);
    w(&mut b, A + 8, ON | 9);
    for (line, flag) in [(11, 4), (15, 32)] {
        b.gpio_mut(PortId::A).set_external(line, Some(true));
        assert_eq!(b.next_event(), None);
        b.gpio_mut(PortId::B).set_external(line, Some(true));
        b.sync(Tick(if line == 11 { 684 } else { 708 }));
        assert_ne!(r(&mut b, A) & flag, 0, "{:?}", b.take_unsupported());
    }
}

#[test]
fn autonomous_bdma_and_adc_wakeup() {
    for dma in [false, true] {
        let mut s = enabled();
        s.set_adc_pad(Pad::Pc2C, Some(1650)).unwrap();
        if dma {
            for (reg, v) in [
                (C + 12, 1 << 31 | 1),
                (0x58025800, 17),
                (0x5802540c, 1),
                (0x58025410, C + 64),
                (0x58025414, 0x38000000),
                (0x58025408, 0xa01),
            ] {
                s.cpu_write32(reg, v).unwrap();
            }
        }
        for (reg, v) in [
            (R + 0xa8, 1 << 29 | 1 << 24 | 1),
            (P + 16, 1 << 11),
            (0xe000ed10, 4),
            (0xe000e10c, 1 << 31),
            (C + 4, 8),
            (C + 8, ON | 5),
        ] {
            s.cpu_write32(reg, v).unwrap();
        }
        s.bus_mut()
            .load_flash((16 + 127) * 4, &0x08000201u32.to_le_bytes());
        s.bus_mut().load_flash(0x200, &[0xfe, 0xe7]);
        s.cpu_mut().set_pc(0x08000102);
        s.run_until(Tick(683));
        assert_eq!(s.snapshot().power, PowerState::StopRunD3);
        s.run_until(Tick(700));
        assert_eq!(s.snapshot().power, PowerState::Run);
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        if dma {
            assert_eq!(s.peek(0x38000000, 4), Some(32768))
        }
    }
}

#[test]
fn fifo_burst() {
    for (burst, sizes, expected) in [
        (1, 0x5000, 32768),
        (2, 0x5000, 32768),
        (1, 0x4800, 0x80008000),
        (1, 0x4000, 0xffffffff),
    ] {
        let mut b = bus();
        ready(&mut b, A, 8193);
        b.set_adc_pad(Pad::Pa0C, Some(if sizes == 0x4000 { 3300 } else { 1650 }))
            .unwrap();
        for (a, v) in [
            (0x40020800, 9),
            (0x40020014, 4),
            (0x40020018, A + 64),
            (0x4002001c, 0x24000000),
            (0x40020024, 7),
            (0x40020010, 0x401 | sizes | burst << 21),
        ] {
            w(&mut b, a, v)
        }
        if burst == 2 {
            halt(&mut b, "burst");
            continue;
        }
        w(&mut b, A + 8, ON | 5);
        b.sync(Tick(725));
        assert_eq!(r(&mut b, 0x40020014), 4);
        b.sync(Tick(770));
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(r(&mut b, 0x40020014), 0);
        for j in 0..(1 << ((sizes >> 11) & 3)) {
            assert_eq!(r(&mut b, 0x24000000 + 4 * j), expected)
        }
    }
}

#[test]
fn asynchronous_clock_and_limits() {
    let mut b = bus();
    w(&mut b, R + 0x58, 3 << 16);
    ready(&mut b, A, 0);
    w(&mut b, A + 28, 0);
    w(&mut b, A + 8, ON | 5);
    op_limit(&mut b, "PCSEL");
    w(&mut b, A + 48, 64);
    op_limit(&mut b, "locked");
    w(&mut b, C + 8, ON);
    b.sync(Tick(1300));
    assert_eq!(b.take_unsupported(), None);
    w(&mut b, C + 8, ON | 1);
    halt(&mut b, "ADCSEL");
    w(&mut b, R + 0x58, 2 << 16);
    w(&mut b, C + 8, 1 << 28 | 1);
    op_limit(&mut b, "BOOST");
}

#[test]
fn arm_after_unobserved_timer_periods() {
    let mut s = enabled();
    for (reg, v) in [
        (R + 0xe8, 1),
        (0x40000004, 32),
        (0x4000002c, 99),
        (0x40000014, 1),
        (0x40000000, 1),
        (A + 12, 1 << 31 | 11 << 5 | 1 << 10),
    ] {
        s.cpu_write32(reg, v).unwrap()
    }
    s.run_until(Tick(1110));
    s.cpu_write32(A + 8, ON | 5).unwrap();
    assert_eq!(s.bus().next_event(), Some(Tick(1160)));
    s.run_until(Tick(1184));
    assert_ne!(s.peek(A, 4).unwrap() & 4, 0);
}

#[test]
fn forced_compare_and_input_capture() {
    for capture in [false, true] {
        let mut b = bus();
        ready(&mut b, A, 3 << 5 | 1 << 10);
        w(&mut b, R + 0xe8, 1);
        if capture {
            w(&mut b, R + 0xe0, 1);
            w(&mut b, 0x5802_0020, 1 << 4);
            w(&mut b, 0x5802_0000, 2 << 2);
            w(&mut b, 0x4000_0018, 1 << 8);
            w(&mut b, 0x4000_0020, 1 << 4);
            b.gpio_mut(PortId::A).set_external(1, Some(false));
        }
        w(&mut b, A + 8, ON | 5);
        if capture {
            b.gpio_mut(PortId::A).set_external(1, Some(true))
        } else {
            w(&mut b, 0x40000018, 5 << 12)
        }
        b.sync(Tick(683));
        assert_eq!(r(&mut b, A) & 4, 0);
        b.sync(Tick(684));
        assert_ne!(r(&mut b, A) & 4, 0, "capture {capture}");
    }
}

#[test]
fn internal_factory_formulas() {
    let mut b = bus();
    ready(&mut b, C, 0);
    w(&mut b, C + 0x308, 1 << 16 | 3 << 22);
    w(&mut b, C + 28, 3 << 18);
    let mut sample = |ch: u32, t| {
        w(&mut b, C + 48, ch << 6);
        w(&mut b, C + 8, ON | 5);
        b.sync(Tick(t));
        r(&mut b, C + 64)
    };
    let ts = sample(18, 684);
    let vref = sample(19, 708);
    let lo = r(&mut b, 0x1ff1e820);
    let hi = r(&mut b, 0x1ff1e840);
    assert_eq!(3300 * r(&mut b, 0x1ff1e860) / vref, 3300);
    assert_eq!(30 + (ts - lo) * 100 / (hi - lo), 30);
}

#[test]
fn switch_changes_before_sample_and_syscfg_reset() {
    let mut b = bus();
    ready(&mut b, A, 0);
    b.set_adc_pad(Pad::Pc2C, Some(3300)).unwrap();
    w(&mut b, A + 28, 1 << 12);
    w(&mut b, A + 48, 12 << 6);
    w(&mut b, R + 0xf4, 2);
    w(&mut b, A + 8, ON | 5);
    b.sync(Tick(665));
    w(&mut b, 0x58000404, 1 << 26);
    b.sync(Tick(684));
    assert_eq!(r(&mut b, A + 64), 0);
    w(&mut b, R + 0x9c, 2);
    w(&mut b, R + 0x9c, 0);
    w(&mut b, A + 8, ON | 5);
    b.sync(Tick(708));
    assert_eq!(r(&mut b, A + 64), 65535);
}

#[test]
fn limit_policy_and_addressed_errors() {
    use mimop::board::OpLimitPolicy;
    for policy in [OpLimitPolicy::Warn, OpLimitPolicy::Strict] {
        let mut s = enabled();
        s.set_op_limit_policy(policy);
        s.cpu_write32(A + 28, 0).unwrap();
        s.cpu_write32(A + 8, ON | 5).unwrap();
        s.step_one();
        assert_eq!(s.is_halted(), policy == OpLimitPolicy::Strict);
        if !s.is_halted() {
            assert!(!s.op_limit_warnings().is_empty())
        }
    }
    let mut b = bus();
    w(&mut b, R + 0xd8, 32);
    w(&mut b, A + 8, ON | 1);
    halt(&mut b, "0x40022008");
    r(&mut b, A + 0x310);
    halt(&mut b, "0x40022310");
}

#[test]
fn concurrent_sync_and_async_domains() {
    let mut b = bus();
    w(&mut b, R + 0x58, 2 << 16);
    w(&mut b, R + 0xd8, 32);
    w(&mut b, R + 0xe0, 1 << 24);
    w(&mut b, A + 0x308, 1 << 16);
    w(&mut b, C + 0x308, 1 << 18);
    for a in [A, C] {
        w(&mut b, a + 8, ON);
        w(&mut b, a + 28, 1)
    }
    b.sync(Tick(640));
    for a in [A, C] {
        w(&mut b, a + 8, ON | 1)
    }
    b.sync(Tick(660));
    assert_eq!(r(&mut b, A) & 1, 1);
    assert_eq!(r(&mut b, C) & 1, 0);
    b.sync(Tick(680));
    for a in [A, C] {
        w(&mut b, a + 8, ON | 5)
    }
    b.sync(Tick(704));
    assert_eq!(r(&mut b, A) & 4, 4);
    assert_eq!(r(&mut b, C) & 4, 0);
    b.sync(Tick(728));
    assert_eq!(r(&mut b, C) & 4, 4);
}

#[test]
fn standby_clears_pending_conversion_but_keeps_drives() {
    let mut s = enabled();
    s.set_adc_pad(Pad::Pc2C, Some(121)).unwrap();
    for (a, v) in [(0xe000ed10, 4), (P + 16, 7), (P + 40, 1), (C + 8, ON | 5)] {
        s.cpu_write32(a, v).unwrap()
    }
    s.cpu_mut().set_pc(0x08000102);
    s.run_until(Tick(800));
    assert_eq!(s.snapshot().power, PowerState::Standby);
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
    s.run_until(Tick(900));
    s.cpu_write32(R + 0xe0, 1 << 24).unwrap();
    assert_eq!(s.adc_pad(Pad::Pc2C), Some(121));
    assert_eq!(s.cpu_read32(C + 8), Ok(1 << 29));
}

#[test]
fn dma_sleep_clock_and_autonomous_memory() {
    for deep in [false, true] {
        let mut s = enabled();
        for (a, v) in [
            (C + 12, 1 << 31 | 1),
            (0x58025800, 17),
            (0x5802540c, 1),
            (0x58025410, C + 64),
            (0x58025414, 0x38000000),
            (0x58025408, 0xa01),
            (R + 0x108, 1 << 24),
            (R + 0xa8, 1 << 24 | 1),
            (P + 16, 1 << 11),
            (0xe000ed10, (deep as u32) << 2),
            (C + 8, ON | 5),
        ] {
            s.cpu_write32(a, v).unwrap()
        }
        s.cpu_mut().set_pc(0x08000102);
        s.run_until(Tick(800));
        if deep {
            assert!(s.halt_reason().is_some_and(|v| v.contains("SRAM4AMEN")))
        } else {
            assert_eq!(s.cpu_read32(0x5802540c), Ok(1))
        }
    }
}

#[test]
fn double_buffer_keeps_draining() {
    for bdma in [false, true] {
        let mut b = bus();
        ready(&mut b, C, 8193);
        b.set_adc_pad(Pad::Pc2C, Some(1650)).unwrap();
        let (d, m, id, mode) = if bdma {
            (0x58025408, 0x58025800, 17, 0x8a21)
        } else {
            (0x40020010, 0x40020800, 115, 0x45001)
        };
        for (a, v) in [
            (m, id),
            (d + 4, 1),
            (d + 8, C + 64),
            (d + 12, 0x38000000),
            (d + 16, 0x38000004),
            (d, mode),
            (C + 8, ON | 5),
        ] {
            w(&mut b, a, v)
        }
        b.sync(Tick(710));
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(r(&mut b, 0x38000004), 32768);
        assert!(b.next_event().is_some());
    }
}

#[test]
fn clearing_overrun_reasserts_dma_without_another_conversion() {
    let mut b = bus();
    ready(&mut b, A, 8193);
    w(&mut b, A + 8, ON | 5);
    b.sync(Tick(900));
    assert_ne!(r(&mut b, A) & 16, 0);
    for (a, v) in [
        (0x40020800, 9),
        (0x40020014, 1),
        (0x40020018, A + 64),
        (0x4002001c, 0x24000000),
        (0x40020010, 0x5001),
    ] {
        w(&mut b, a, v)
    }
    assert_eq!(r(&mut b, 0x40020014), 1);
    w(&mut b, A, 16);
    assert_eq!(r(&mut b, 0x40020014), 0);
    assert_eq!(b.next_event(), None);
}
#[test]
fn invalid_adc_stream_direction_names_endpoint() {
    let mut b = bus();
    ready(&mut b, A, 1);
    for (a, v) in [
        (0x40020800, 9),
        (0x40020014, 1),
        (0x40020018, A + 64),
        (0x4002001c, 0x24000000),
        (0x40020010, 0x2841),
    ] {
        w(&mut b, a, v)
    }
    halt(&mut b, "ADC");
}

#[test]
fn guest_start_and_eoc_poll_in_batch() {
    // Two ALU instructions, STR to CR, poll ISR.EOC, then read DR.
    let mut s = enabled();
    s.set_adc_pad(Pad::Pa0C, Some(825)).unwrap();
    s.bus_mut().load_flash(
        0x300,
        &[
            0, 0x22, 1, 0x32, 0x81, 0x60, 2, 0x68, 0x52, 7, 0xfc, 0xd5, 3, 0x6c, 0xfe, 0xe7,
        ],
    );
    s.cpu_mut().set_pc(0x08000300);
    s.cpu_mut().r[..2].copy_from_slice(&[A, ON | 5]);
    let mut step = s.fork().unwrap();
    for t in [685, 686, 720] {
        while step.current_tick() < Tick(t) {
            assert!(step.step_one())
        }
        s.run_until(Tick(t));
        assert!(step.save_state().unwrap() == s.save_state().unwrap());
        if t < 720 {
            assert_eq!(s.peek(A, 4).unwrap() & 4 != 0, t == 686)
        }
    }
    assert_eq!(s.cpu().r[3], 16384);
}

#[test]
fn timer_edges_while_busy_are_discarded() {
    let mut b = bus();
    ready(&mut b, A, 11 << 5 | 1 << 10);
    for (reg, value) in [
        (R + 0xe8, 1),
        (0x40000004, 32),
        (0x4000002c, 9),
        (0x40000014, 1),
        (A + 8, ON | 5),
        (0x40000000, 1),
    ] {
        w(&mut b, reg, value);
    }
    // First trigger at 670, SAR completes at 694. The next edge is 700.
    b.sync(Tick(694));
    assert_eq!(b.next_event(), Some(Tick(700)));
    r(&mut b, A + 64);
    b.sync(Tick(723));
    assert_eq!(r(&mut b, A) & 4, 0);
    b.sync(Tick(724));
    assert_ne!(r(&mut b, A) & 4, 0);
}

#[test]
fn dr_low_lane_only() {
    for a in [A, A + 256, C] {
        for size in [1, 2, 4] {
            let mut b = bus();
            ready(&mut b, a, 0);
            b.set_adc_pad(if a == C { Pad::Pc2C } else { Pad::Pa0C }, Some(3300))
                .unwrap();
            w(&mut b, a + 8, ON | 5);
            b.sync(Tick(684));
            let dr = a + 64;
            assert!(b.read8(&(), dr + 1).is_err());
            assert!(b.read16(&(), a).is_err());
            assert!(b.write16(&(), dr, 0).is_err());
            assert_ne!(r(&mut b, a) & 4, 0);
            let value = match size {
                1 => u32::from(b.read8(&(), dr).unwrap()),
                2 => u32::from(b.read16(&(), dr).unwrap()),
                _ => r(&mut b, dr),
            };
            assert_eq!(value, if size == 1 { 255 } else { 65535 });
            assert_eq!(r(&mut b, a) & 4, 0);
        }
    }
}

#[test]
fn circular_dr_widths() {
    for (d, m, id) in [
        (0x40020010, 0x40020800, 115),
        (0x40020410, 0x40020820, 115),
        (0x58025408, 0x58025800, 17),
    ] {
        for n in 0..3 {
            let mut b = bus();
            ready(&mut b, C, 8195);
            w(&mut b, R + 0xd8, 35);
            b.set_adc_pad(Pad::Pc2C, Some(3300)).unwrap();
            let ram = 0x38000000;
            let mode = if id == 17 {
                0xa1 | (n * 0x500)
            } else {
                0x501 | (n * 0x2800)
            };
            for (a, v) in [
                (m, id),
                (d + 4, 2),
                (d + 8, C + 64),
                (d + 12, ram),
                (d, mode),
                (C + 8, ON | 5),
            ] {
                w(&mut b, a, v)
            }
            b.sync(Tick(708));
            assert_eq!(b.take_unsupported(), None);
            assert_eq!(r(&mut b, ram), [0xffff, 0xffffffff, 0xffff][n as usize]);
            b.set_adc_pad(Pad::Pc2C, Some(0)).unwrap();
            b.sync(Tick(790));
            assert_eq!(r(&mut b, ram), 0);
            assert_eq!(r(&mut b, d + 4), 2, "{d:x} {n}");
        }
    }
}

#[test]
fn queued_eos_survives_batch_and_restore() {
    let mut fast = enabled();
    fast.cpu_write32(A + 4, 4).unwrap(); // EOCIE
    fast.cpu_write32(A + 0x30, 3).unwrap();
    fast.cpu_write32(A + 8, ON | 5).unwrap();
    let mut step = fast.fork().unwrap();
    for tick in [705, 746] {
        fast.run_until(Tick(tick));
        while step.current_tick() < Tick(tick) {
            assert!(step.step_one());
        }
        assert!(fast.save_state().unwrap() == step.save_state().unwrap());
    }
    // Software can observe a completed scan before its EOS reaches DR.
    assert_eq!(fast.peek(A + 8, 4).unwrap() & 4, 0);
    let mut copy = fast.fork().unwrap();
    for expected in [4, 4, 4, 12] {
        assert_eq!(copy.cpu_read32(A).unwrap() & 12, expected);
        assert!(copy.bus().irq_line(18));
        copy.cpu_read32(A + 64).unwrap();
    }
    assert!(!copy.bus().irq_line(18));
    assert_eq!(copy.cpu_read32(A).unwrap() & 12, 8);
}

const DAC: u32 = 0x40007400;

#[test]
fn adc2_scans_both_dac_channels_in_circular_dma() {
    let mut b = bus();
    let a = A + 256;
    ready(&mut b, a, 3 | (6 << 2) | (1 << 12) | (1 << 13));
    w(&mut b, R + 0xe8, 1 << 29);
    w(&mut b, DAC + 60, 0x30003);
    w(&mut b, DAC, 0x10001);
    w(&mut b, DAC + 8, 2047);
    w(&mut b, DAC + 20, 4095);
    // monazite-rt scans DAC1/2 followed by PA6, PB0 and PC0.
    for (pad, mv) in [(Pad::Pa6, 825), (Pad::Pb0, 1650), (Pad::Pc0, 2475)] {
        b.set_adc_pad(pad, Some(mv)).unwrap();
    }
    w(&mut b, a + 28, (3 << 16) | (1 << 3) | (3 << 9));
    w(
        &mut b,
        a + 48,
        4 | (16 << 6) | (17 << 12) | (3 << 18) | (9 << 24),
    );
    w(&mut b, a + 52, 10);
    // DMA1 stream 7, halfword, MINC, circular. DMAMUX1 request 10.
    let stream = 0x400200b8;
    w(&mut b, 0x4002081c, 10);
    w(&mut b, stream + 4, 5);
    w(&mut b, stream + 8, a + 64);
    w(&mut b, stream + 12, 0x30000000);
    w(&mut b, stream, 0x2d01);
    w(&mut b, a + 8, ON | 5);
    b.sync(Tick(800));
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(r(&mut b, 0x30000000), 0x0fff07ff);
    assert_eq!(r(&mut b, 0x30000004), 0x08000400);
    assert_eq!(b.read16(&(), 0x30000008), Ok(3072));
    w(&mut b, DAC + 32, 0x1230456);
    b.sync(Tick(1000));
    assert_eq!(r(&mut b, 0x30000000), 0x01230456);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn dac_normal_modes_route_internal_and_pad_voltages() {
    for mode in 0..4 {
        for (a, ch) in [(A, 18), (A + 256, 19), (A + 256, 16), (A + 256, 17)] {
            let mut b = bus();
            ready(&mut b, a, 0);
            w(&mut b, R + 0xe8, 1 << 29);
            w(&mut b, DAC + 60, mode * 0x10001);
            w(&mut b, DAC, 0x10001);
            w(&mut b, DAC + 32, 0x4000800);
            w(&mut b, a + 28, 1 << ch);
            w(&mut b, a + 48, ch << 6);
            w(&mut b, a + 8, ON | 5);
            b.sync(Tick(684));
            let connected = if ch >= 18 { mode != 3 } else { mode & 1 != 0 };
            assert_eq!(
                r(&mut b, a + 64),
                if connected { 32768 >> (ch & 1) } else { 0 },
                "mode {mode}, channel {ch}"
            );
        }
    }
}

#[test]
fn circular_dma_batches_match_single_steps() {
    let mut seed = 0x934a_127bu32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for case in 0..16 {
        let mut s = powered();
        s.run_until(Tick(640));
        s.cpu_write32(R + 0xd8, 35).unwrap();
        s.cpu_write32(R + 0xe0, 1 << 24).unwrap();
        if case % 3 == 1 {
            s.cpu_write32(0xe000_ed94, 5).unwrap();
        }
        for (a, d, mux, req, buf) in [
            (A, 0x40020010, 0x40020800, 9, 0x30000000),
            (C, 0x40020410, 0x40020820, 115, 0x30000080),
        ] {
            let n = random() % 8 + 1;
            let smp = random() % 6;
            let irq = if case % 5 == 0 { 16 } else { 0 };
            for (addr, v) in [
                (a + 12, 1 << 31 | 3 | 1 << 13),
                (a + 20, smp),
                (a + 48, random() % 4),
                (a + 8, ON | 1),
                (mux, req),
                (d + 4, n),
                (d + 8, a + 64),
                (d + 12, buf),
                (d, 0x2d01 | irq),
            ] {
                s.cpu_write32(addr, v).unwrap();
            }
        }
        s.run_until(Tick(660));
        for a in [A, C] {
            s.cpu_write32(a + 8, ON | 5).unwrap();
        }
        if case % 2 == 0 {
            // Interleave CPU reads and stores with the circular overwrite.
            s.bus_mut()
                .load_flash(0x100, &[1, 0x88, 2, 0x80, 0xfc, 0xe7]);
            s.cpu_mut().r[0] = 0x30000000;
            s.cpu_mut().r[2] = 0xace;
        }
        let mut step = s.fork().unwrap();
        for _ in 0..3 {
            let end = Tick(s.current_tick().0 + u64::from(random() % 5000 + 100));
            let before = s.batch_exits();
            s.run_until(end);
            if case % 5 != 0 {
                assert_eq!(s.batch_exits() - before, 1);
            }
            while step.current_tick() < end {
                assert!(step.step_one());
            }
            assert_eq!(s.snapshot(), step.snapshot());
            assert!(
                s.save_state().unwrap() == step.save_state().unwrap(),
                "case {case} at {end:?}"
            );
            let value = Some(random() % 3301);
            for sys in [&mut s, &mut step] {
                sys.bus_mut().set_adc_pad(Pad::Pa0C, value).unwrap();
            }
        }
    }
}

#[test]
fn watchdog_laps_stop_before_systick_and_observe_dma_ram() {
    for observe in [false, true] {
        let mut s = powered();
        s.run_until(Tick(640));
        for (a, v) in [
            (R + 0xd8, 33),
            (R + 0xe0, 1 << 24),
            (A + 12, 1 << 31 | 3 | 1 << 13),
            (A + 8, ON | 1),
            (0x40020800, 9),
            (0x40020014, 3),
            (0x40020018, A + 64),
            (0x4002001c, 0x30000000),
            (0x40020010, 0x2d01),
            (0xe000ed94, 5),
            (0x58004800, 0xcccc),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(660));
        s.cpu_write32(A + 8, ON | 5).unwrap();
        s.cpu_write32(0xe000e014, 3499).unwrap();
        s.cpu_write32(0xe000e018, 0).unwrap();
        s.cpu_write32(0xe000e010, 7).unwrap();
        // NOP or LDRH r3,[r2], then a reload and a back edge.
        let first = if observe { [0x13, 0x88] } else { [0, 0xbf] };
        s.bus_mut()
            .load_flash(0x110, &[first[0], first[1], 1, 0x60, 0xfc, 0xe7]);
        s.cpu_mut().set_pc(0x08000110);
        s.cpu_mut().r[0] = 0x58004800;
        s.cpu_mut().r[1] = 0xaaaa;
        s.cpu_mut().r[2] = 0x30000000;
        let mut step = s.fork().unwrap();
        for end in [3000, 4160, 4500] {
            s.run_until(Tick(end));
            while step.current_tick() < Tick(end) {
                assert!(step.step_one());
            }
            assert_eq!(s.snapshot(), step.snapshot());
            assert!(s.save_state().unwrap() == step.save_state().unwrap());
        }
        assert_eq!(s.poll_ff_ticks() > 0, !observe);
    }
}

// RM0433 §27.3 and DS12110 table 81. HSI is 64 MHz and CL is 1 µF.
#[test]
fn reference_scale_controls_adc_after_startup() {
    const V: u32 = 0x58003c00;
    let mut b = bus();
    ready(&mut b, A, 0);
    w(&mut b, R + 0xf4, 1 << 15);
    assert_eq!(r(&mut b, V), 2);
    w(&mut b, V, 17);
    b.sync(Tick(32659));
    assert_eq!(r(&mut b, V), 17);
    b.sync(Tick(32660));
    assert_eq!(r(&mut b, V), 25);
    b.set_adc_pad(Pad::Pa0C, Some(1024)).unwrap();
    w(&mut b, A + 8, ON | 5);
    b.sync(Tick(32684));
    assert_eq!(r(&mut b, A + 64), 32768);
    w(&mut b, R + 0x9c, 1 << 15);
    w(&mut b, R + 0x9c, 0);
    assert_eq!(r(&mut b, V), 2);
}

// RM0433 §25.4.4, ADC3_IN18.
#[test]
fn configurable_sensor_voltage() {
    let mut b = bus();
    ready(&mut b, C, 0);
    b.set_analog_internal(250, Some(1650));
    w(&mut b, C + 0x308, 1 << 16 | 1 << 23);
    w(&mut b, C + 48, 18 << 6);
    w(&mut b, C + 8, ON | 5);
    b.sync(Tick(684));
    assert_eq!(r(&mut b, C + 64), 32768);
}

// RM0433 §§28.3, 28.7. Interrupt flags clear independently of C1VAL.
#[test]
fn comparator_window_and_latched_status() {
    const COMP: u32 = 0x58003800;
    let mut b = bus();
    w(&mut b, R + 0xf4, 1 << 14);
    b.set_analog_internal(251, Some(1200));
    b.set_adc_pad(Pad::Pb0, Some(750)).unwrap();
    w(&mut b, COMP + 12, 7 | 1 << 16 | 64);
    w(&mut b, COMP + 16, 1 | 16 | 2 << 16);
    assert_eq!(r(&mut b, COMP) & 3, 1);
    assert_ne!(r(&mut b, COMP) & (1 << 16), 0);
    w(&mut b, COMP + 4, 1 << 16);
    assert_eq!(r(&mut b, COMP), 1);
    b.set_adc_pad(Pad::Pb0, Some(950)).unwrap();
    assert_eq!(r(&mut b, COMP) & 3, 3);
}

// RM0433 §§29.3 and 29.6.1. OPAMP1 takes PB0 and drives PC4.
#[test]
fn opamp1_drives_adc1_in4() {
    for (cfg, code) in [
        (0x61, 413 * 65536 / 3300),
        (0x4041, 1652 * 65536 / 3300),
        (0xc041, 65535),
    ] {
        let mut b = bus();
        ready(&mut b, A, 0);
        b.set_adc_pad(Pad::Pb0, Some(413)).unwrap();
        w(&mut b, R + 0xec, 16);
        w(&mut b, 0x40009000, cfg);
        w(&mut b, A + 28, 16);
        w(&mut b, A + 48, 4 << 6);
        w(&mut b, A + 8, ON | 5);
        b.sync(Tick(684));
        assert_eq!(r(&mut b, A + 64), code);
    }
}

// RM0433 §29.6.1. VM_SEL takes PC5 or PA7, and FORCE_VP a fraction of VDDA.
#[test]
fn opamp1_standalone_compares_its_pins() {
    for (cfg, code) in [
        (1, 65535),
        (0x21, 0),
        (0x3063, 2970 * 65536 / 3300),
        (0x1063, 330 * 65536 / 3300),
    ] {
        let mut b = bus();
        ready(&mut b, A, 0);
        b.set_adc_pad(Pad::Pb0, Some(413)).unwrap();
        b.set_adc_pad(Pad::Pc5, Some(412)).unwrap();
        b.set_adc_pad(Pad::Pa7, Some(414)).unwrap();
        w(&mut b, R + 0xec, 16);
        w(&mut b, 0x40009000, cfg);
        w(&mut b, A + 28, 16);
        w(&mut b, A + 48, 4 << 6);
        w(&mut b, A + 8, ON | 5);
        b.sync(Tick(684));
        assert_eq!(r(&mut b, A + 64), code);
        assert_eq!(b.take_unsupported(), None);
    }
}

// RM0433 §29.3.5. CALOUT falls for both differential pairs.
#[test]
fn opamp_calibration_finds_the_trim_code() {
    let mut b = bus();
    w(&mut b, R + 0xec, 16);
    for base in [0x40009000, 0x40009010] {
        for high_speed in [0, 1] {
            let trim = base + 4 + 4 * high_speed;
            assert_eq!(r(&mut b, trim), 0x1010);
            for (calsel, shift) in [(3, 0), (1, 8)] {
                let csr = 1 << 18 | calsel << 12 | 1 << 11 | high_speed << 8 | 1;
                w(&mut b, base, csr);
                w(&mut b, trim, 0);
                assert_eq!(r(&mut b, base), csr | 1 << 30);
                let code = (0..32)
                    .find(|code| {
                        w(&mut b, trim, code << shift);
                        r(&mut b, base) == csr
                    })
                    .unwrap();
                assert_eq!(code, 16);
                // The factory code applies while USERTRIM is clear.
                w(&mut b, trim, 0);
                w(&mut b, base, csr & !(1 << 18));
                assert_eq!(r(&mut b, base), csr & !(1 << 18));
            }
            w(&mut b, trim, !0);
            assert_eq!(r(&mut b, trim), 0x1f1f);
        }
    }
    w(&mut b, R + 0x94, 16);
    w(&mut b, R + 0x94, 0);
    assert_eq!(r(&mut b, 0x40009004), 0x1010);
    assert_eq!(b.take_unsupported(), None);
}

// RM0433 §30.8. A snapshot preserves the integrator before the last input.
#[test]
fn dfsdm_parallel_restore() {
    use mimop::state::SaveState;
    let mut s = program(&[0xbf30, 0xe7fe]);
    const D: u32 = 0x40017000;
    for (a, v) in [
        (R + 0xf0, 1 << 28),
        (D, 0x80002080),
        (D + 0x114, 3),
        (D + 0x100, 0x20001),
        (D + 16, 2),
        (D + 16, 3),
        (D + 16, 4),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    let bytes = s.save_state().unwrap();
    s.restore_state(&bytes).unwrap();
    s.cpu_write32(D + 16, 5).unwrap();
    assert_eq!(s.cpu_read32(D + 0x11c).unwrap(), 14 << 8);
}

// RM0433 §§25.4.28 and 30.4. Accepted signed data acknowledges EOC.
#[test]
fn adc_to_dfsdm() {
    let mut b = bus();
    ready(&mut b, A, 2);
    b.set_adc_pad(Pad::Pa0C, Some(1650)).unwrap();
    let d = 0x40017000;
    w(&mut b, R + 0xf0, 1 << 28);
    w(&mut b, d, 0x80001080);
    w(&mut b, d + 0x114, 0);
    w(&mut b, d + 0x100, 0x20001);
    w(&mut b, A + 8, ON | 5);
    b.sync(Tick(684));
    assert_eq!(r(&mut b, A) & 4, 0);
    assert_eq!(r(&mut b, d + 0x11c), 0xff800000);
}

// RM0433 §§12, 30.6. DMAMUX1 request 101 consumes FLT0 regular data.
#[test]
fn dfsdm_dma() {
    let mut b = bus();
    let d = 0x40017000;
    let c = 0x40020010;
    for (a, v) in [
        (R + 0xd8, 1),
        (R + 0xf0, 1 << 28),
        (d, 0x80002080),
        (d + 0x100, 0x220001),
        (0x40020800, 101),
        (c + 4, 1),
        (c + 8, d + 0x11c),
        (c + 12, 0x38000000),
        (c, 0x5001),
        (d + 16, 42),
    ] {
        w(&mut b, a, v);
    }
    b.sync(Tick(2));
    assert_eq!(r(&mut b, 0x38000000), 42 << 8);
    assert_eq!(r(&mut b, d + 0x108) & 2, 0);
}

// RM0433 §39.4.27, TIM3 TI1SEL.
#[test]
fn comp_capture() {
    let mut b = bus();
    let tim = 0x40000400;
    for (a, v) in [
        (R + 0xf4, 1 << 14),
        (R + 0xe8, 2),
        (tim + 0x68, 1),
        (tim + 24, 1),
        (tim + 32, 1),
        (0x5800380c, 7 | 1 << 16),
    ] {
        w(&mut b, a, v);
    }
    b.set_adc_pad(Pad::Pb0, Some(2000)).unwrap();
    assert_eq!(r(&mut b, tim + 16) & 2, 2);
}

// RM0433 §§25.4.32 and 25.7.4. CDR2 preserves each converter's full shifted result.
#[test]
fn dual_cdr2_alternates_master_and_slave_for_cpu_and_dma() {
    for dma in [false, true] {
        let mut s = program(&[0xe7fe]);
        let b = s.bus_mut();
        b.set_adc_pad(Pad::Pa0C, Some(825)).unwrap();
        b.set_adc_pad(Pad::Pa1C, Some(1650)).unwrap();
        w(b, R + 0xd8, 33);
        w(b, A + 0x308, 1 << 16 | 2 << 14 | 6);
        for a in [A, A + 256] {
            w(b, a + 8, ON);
        }
        s.run_until(Tick(640));
        let b = s.bus_mut();
        for (a, ch) in [(A, 0), (A + 256, 1)] {
            w(b, a + 12, 1 << 31 | u32::from(dma && a == A));
            w(b, a + 16, 4 << 28);
            w(b, a + 28, 1 << ch);
            w(b, a + 48, ch << 6);
            w(b, a + 8, ON | 1);
        }
        s.run_until(Tick(660));
        let b = s.bus_mut();
        if dma {
            w(b, 0x40020800, 9);
            w(b, 0x40020014, 2);
            w(b, 0x40020018, A + 0x310);
            w(b, 0x4002001c, 0x24000000);
            w(b, 0x40020010, 0x5401);
        }
        w(b, A + 8, ON | 5);
        s.run_until(Tick(700));
        let b = s.bus_mut();
        assert_eq!(b.take_unsupported(), None);
        if dma {
            assert_eq!(r(b, 0x40020014), 0);
            assert_eq!(r(b, 0x24000000), 0x40000);
            assert_eq!(r(b, 0x24000004), 0x80000);
        } else {
            assert_eq!(r(b, A + 0x310), 0x40000);
            let mut restored = s.fork().unwrap();
            for s in [&mut s, &mut restored] {
                assert_eq!(r(s.bus_mut(), A + 0x310), 0x80000);
            }
        }
    }
}

// RM0433 Table 252, §30.8.1. TIM6 update pulse starts an injected conversion.
#[test]
fn dfsdm_injected_timer_pulse() {
    let mut b = bus();
    let d = 0x40017000;
    let t = 0x40001000;
    for (a, v) in [
        (R + 0xe8, 16),
        (R + 0xf0, 1 << 28),
        (d, 0x80002080),
        (d + 0x100, 0x2701),
        (t + 4, 32),
        (d + 16, 12),
        (t + 20, 1),
        (d + 16, 33),
    ] {
        w(&mut b, a, v);
        assert_eq!(b.take_unsupported(), None);
    }
    assert_eq!(r(&mut b, d + 0x118), 33 << 8);
}

// RM0433 §§8.7, 30.4. Closing the APB2 gate masks an unread DFSDM result.
#[test]
fn dfsdm_irq_across_gate_and_restore() {
    use mimop::state::SaveState;
    let mut s = program(&[0xe7fe]);
    const D: u32 = 0x40017000;
    for (a, v) in [
        (R + 0xf0, 1 << 28),
        (D, 0x80002080),
        (D + 0x104, 2),
        (D + 0x100, 0x20001),
        (D + 16, 17),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert!(s.step_one());
    assert!(s.scs().nvic.is_pending(110));
    s.cpu_write32(R + 0xf0, 0).unwrap();
    s.cpu_write32(0xe000_e28c, 1 << 14).unwrap();
    assert!(s.step_one());
    assert!(!s.scs().nvic.is_pending(110));
    let state = s.save_state().unwrap();
    s.restore_state(&state).unwrap();
    assert!(s.step_one());
    assert!(!s.scs().nvic.is_pending(110));
    s.cpu_write32(R + 0xf0, 1 << 28).unwrap();
    assert!(s.step_one());
    assert!(s.scs().nvic.is_pending(110));
    assert_eq!(s.cpu_read32(D + 0x11c).unwrap(), 17 << 8);
}
