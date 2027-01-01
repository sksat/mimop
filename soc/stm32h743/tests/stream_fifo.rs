mod common;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::system::Stm32h743System as System;
const S: u32 = 0x40020010;
const A: u32 = 0x24000000;
const B: u32 = 0x30000000;
fn start(cr: u32, fcr: u32, count: u32) -> System {
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (0x580244d8, 1),
        (0x580244e8, 1),
        (0x40020800, 22),
        (0x4000000c, 256),
        (A, 0x44332211),
        (A + 4, 0x88776655),
        (S + 4, count),
        (S + 8, A),
        (S + 12, B),
        (S + 20, fcr),
        (S, cr | 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s
}
#[test]
fn packed_suspend_and_resume_snapshot() {
    // RM0433 §§15.3.12–16, 15.5.10. TIM2_UP paces reads from a separate address.
    let mut s = start(0x4600, 7, 8);
    for n in 1..=4 {
        s.cpu_write32(0x40000014, 1).unwrap();
        s.run_until(Tick(n));
    }
    assert_eq!(s.cpu_read32(S + 4), Ok(4));
    assert_eq!(s.cpu_read32(S + 20), Ok(15));
    assert_eq!(s.cpu_read32(B), Ok(0));
    let snapshot = s.save_state().unwrap();
    let mut restored = common::program(&[0xe7fe]);
    restored.restore_state(&snapshot).unwrap();
    for sys in [&mut s, &mut restored] {
        sys.cpu_write32(S, 0).unwrap();
        assert_eq!(sys.cpu_read32(B), Ok(0x44332211));
        assert_eq!(sys.cpu_read32(S + 20), Ok(39));
        assert_eq!(sys.cpu_read32(S - 16).unwrap() & 32, 32);
    }
    assert_eq!(s.save_state().unwrap(), restored.save_state().unwrap());
}
#[test]
fn packing_stride_and_threshold_error() {
    // RM0433 §§15.3.9, 15.3.12–14, 15.3.20 and Table 114.
    for (cr, n, word) in [
        (0x4680, 4, 0x44332211),
        (0x1680, 2, 0x44332211),
        (0xa680, 2, 0x5511),
    ] {
        let mut s = start(cr, 7, n);
        assert_eq!(s.cpu_read32(B), Ok(word));
        assert_eq!(s.cpu_read32(S - 16).unwrap() & 32, 32);
    }
    let mut s = start(0x5680 | 1 << 23, 0x84, 4);
    assert_eq!(s.cpu_read32(S - 16), Ok(1));
    assert_eq!(s.cpu_read32(S).unwrap() & 1, 0);
}

#[test]
fn partitioned_timer_fifo_matches_steps() {
    // RM0433 §§15.3.10–14. A timer update samples one byte per request.
    let mut single = start(0x4700, 5, 8);
    single.cpu_write32(0x4000002c, 9).unwrap();
    single.cpu_write32(0x40000014, 1).unwrap();
    single.cpu_write32(0x40000000, 1).unwrap();
    let initial = single.save_state().unwrap();
    for _ in 0..100 {
        single.step_one();
    }
    let end = single.bus_mut().now();
    let expected = single.save_state().unwrap();
    for seed in 0..8u32 {
        let mut run = common::program(&[0xe7fe]);
        run.restore_state(&initial).unwrap();
        let mut x = seed;
        let mut t = 0;
        while t < end.0 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            t = if seed == 0 {
                end.0
            } else {
                (t + 1 + (x % 31) as u64).min(end.0)
            };
            run.run_until(Tick(t));
        }
        assert!(run.save_state().unwrap() == expected, "seed {seed}");
    }
}

#[test]
fn prefetch_and_priority() {
    // RM0433 §§15.3.6, 15.3.8, 15.5.5. TIM2_UP feeds both streams.
    let mut s = start(0x104641, 7, 16);
    assert_eq!(s.cpu_read32(S + 20), Ok(47));
    assert_eq!(s.cpu_read32(S).unwrap() & (1 << 20), 1 << 20);
    s.cpu_write32(B, 0x12345678).unwrap();
    for (a, v) in [
        (0x40020804, 22),
        (S + 28, 1),
        (S + 32, A),
        (S + 36, B + 32),
        (S + 24, 0x30001),
        (0x40000014, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(2));
    assert_eq!(s.cpu_read32(B + 32), Ok(0x11));
    assert_eq!(s.cpu_read32(A), Ok(0x44332200));
}

#[test]
fn ahb_boundary_is_diagnostic() {
    // RM0433 §15.3.13. The bus error has no corresponding DMA flag.
    let mut s = start(0x5680 | 1 << 23, 7, 0);
    s.cpu_write32(S, 0).unwrap();
    s.cpu_write32(S - 8, 0x3d).unwrap();
    s.cpu_write32(S + 4, 4).unwrap();
    s.cpu_write32(S + 12, B + 1020).unwrap();
    s.cpu_write32(S, 0x5681 | 1 << 23).unwrap();
    common::halt(s.bus_mut(), "1 KiB");
    assert_eq!(s.cpu_read32(S - 16).unwrap() & 9, 0);
}

#[test]
fn hardware_overrides_on_enable() {
    // RM0433 §15.5.5. Check the register image after EN latches.
    for (cr, fcr, mask, expected) in [
        (0x8200, 0, 0x8000, 0),
        (0x208200, 7, 0x8000, 0),
        (0x40000, 0, 256, 256),
        (0x120, 0, 256, 0),
    ] {
        let mut s = start(cr, fcr, 8);
        assert_eq!(s.cpu_read32(S).unwrap() & mask, expected);
        if cr & 32 != 0 {
            assert_eq!(s.cpu_read32(S + 4), Ok(65535));
        }
    }
}

#[test]
fn last_peripheral_request_flushes_without_zeroing_count() {
    // RM0433 §§15.3.15–17. Both the single and burst LAST lines terminate PFCTRL.
    for (burst, expected, count) in [(false, 0x11, 1), (true, 0x44332211, 4)] {
        let mut s = start(0x204620, 7, 1);
        s.bus_mut().dma_last_request(0, 0, burst);
        assert_eq!(s.cpu_read32(B), Ok(expected));
        assert_eq!(s.cpu_read32(S + 4), Ok(65535 - count));
        assert_eq!(s.cpu_read32(S).unwrap() & 1, 0);
        assert_eq!(s.cpu_read32(S - 16).unwrap() & 32, 32);
    }
}

#[test]
fn direct_tx_preloads_exactly_one_item() {
    // RM0433 §15.3.14. Later stores affect only data still outside the preload register.
    let mut s = start(0x640, 0, 2);
    s.cpu_write32(B, 0x9911).unwrap();
    s.cpu_write32(0x40000014, 1).unwrap();
    s.run_until(Tick(1));
    assert_eq!(s.cpu_read32(A), Ok(0x44332200));
    let mut s = s.fork().unwrap();
    s.cpu_write32(B, 0xffff).unwrap();
    s.cpu_write32(0x40000014, 1).unwrap();
    s.run_until(Tick(2));
    assert_eq!(s.cpu_read32(A), Ok(0x44339900));
}
