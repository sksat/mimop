use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::{
    bus::Stm32f411Bus,
    tim::{Tim, TimId, reg},
};

#[test]
fn ug_urs_udis_and_prescaler_preload() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::PSC, 3, !0, Tick(0));
    t.write(reg::ARR, 100, !0, Tick(0));
    t.write(reg::CR1, 1 << 2, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    assert_eq!(t.read(reg::SR, Tick(0)) & 1, 0);
    t.write(reg::CR1, 1, !0, Tick(0));
    t.sync(Tick(3));
    assert_eq!(t.read(reg::CNT, Tick(3)), 0);
    t.sync(Tick(4));
    assert_eq!(t.read(reg::CNT, Tick(4)), 1);
    t.write(reg::CR1, 1 | (1 << 1), !0, Tick(4));
    t.write(reg::PSC, 0, !0, Tick(4));
    t.write(reg::EGR, 1, !0, Tick(4));
    assert_eq!(t.read(reg::CNT, Tick(4)), 0);
    t.sync(Tick(8));
    assert_eq!(t.read(reg::CNT, Tick(8)), 1);
}

#[test]
fn zero_active_arr_blocks_until_loaded() {
    let mut t = Tim::new(TimId::Three);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 0, !0, Tick(0));
    t.write(reg::DIER, 1, !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    assert_eq!(t.next_event(), None);
    t.sync(Tick(10));
    assert_eq!(t.read(reg::SR, Tick(10)), 0);
    assert_eq!(t.read(reg::CNT, Tick(10)), 0);
    t.write(reg::ARR, 3, !0, Tick(10));
    assert_eq!(t.next_event(), Some(Tick(14)));
    t.sync(Tick(14));
    assert_eq!(t.read(reg::SR, Tick(14)) & 1, 1);
}

#[test]
fn zero_preloaded_arr_requires_ug() {
    let mut t = Tim::new(TimId::Three);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 0, !0, Tick(0));
    t.write(reg::DIER, 1, !0, Tick(0));
    t.write(reg::CR1, 0x81, !0, Tick(0));
    t.write(reg::ARR, 3, !0, Tick(0));
    assert_eq!(t.next_event(), None);
    t.sync(Tick(10));
    assert_eq!(t.read(reg::CNT, Tick(10)), 0);
    t.write(reg::EGR, 1, !0, Tick(10));
    assert_eq!(t.read(reg::SR, Tick(10)) & 1, 1);
    t.write(reg::SR, 0, !0, Tick(10));
    assert_eq!(t.next_event(), Some(Tick(14)));
}

#[test]
fn loading_zero_arr_mid_batch_freezes_prescaler_phase() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::PSC, 2, !0, Tick(0));
    t.write(reg::ARR, 1, !0, Tick(0));
    t.write(reg::CR1, 0x85, !0, Tick(0));
    t.sync(Tick(3));
    t.write(reg::ARR, 0, !0, Tick(3));
    t.sync(Tick(9));
    assert_eq!(t.read(reg::CNT, Tick(9)), 0);
    t.write(reg::PSC, 0, !0, Tick(9));
    t.write(reg::CR1, 9, !0, Tick(9));
    t.write(reg::ARR, 1, !0, Tick(9));
    assert_eq!(t.next_event(), Some(Tick(15)));
}

#[test]
fn enabled_output_compare_pin_is_supported() {
    let mut t = Tim::new(TimId::Three);
    assert_eq!(t.write(reg::CCER, 1, !0, Tick(0)), None);
    assert_eq!(t.output(0), Some(false));
}

#[test]
fn ug_with_udis_resets_phase_without_transferring_preloads() {
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 5, !0, Tick(0));
    t.write(reg::PSC, 3, !0, Tick(0));
    t.write(reg::RCR, 1, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    t.write(reg::SR, 0, !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    t.sync(Tick(6));
    t.write(reg::CR1, 3, !0, Tick(6));
    t.write(reg::PSC, 0, !0, Tick(6));
    t.write(reg::CNT, 4, !0, Tick(6));
    t.write(reg::EGR, 1, !0, Tick(6));
    assert_eq!(t.read(reg::CNT, Tick(6)), 0);
    assert_eq!(t.read(reg::SR, Tick(6)) & 1, 0);
    t.sync(Tick(9));
    assert_eq!(t.read(reg::CNT, Tick(9)), 0);
    t.sync(Tick(10));
    assert_eq!(t.read(reg::CNT, Tick(10)), 1);
}

#[test]
fn ug_with_udis_does_not_reload_repetition_counter() {
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 1, !0, Tick(0));
    t.write(reg::RCR, 1, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    t.write(reg::SR, 0, !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    t.sync(Tick(2));
    t.write(reg::CR1, 3, !0, Tick(2));
    t.write(reg::EGR, 1, !0, Tick(2));
    t.write(reg::CR1, 1, !0, Tick(2));
    t.sync(Tick(4));
    assert_eq!(t.read(reg::SR, Tick(4)) & 1, 1);
}

#[test]
fn pending_ccr_preload_transfers_before_whole_period_shortcut() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 3, !0, Tick(0));
    t.write(reg::CCMR1, 1 << 3, !0, Tick(0));
    t.write(reg::CCR1, 1, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    t.write(reg::SR, 0, !0, Tick(0));
    t.write(reg::CCR1, 2, !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    t.sync(Tick(4));
    t.write(reg::SR, 0, !0, Tick(4));
    t.sync(Tick(5));
    assert_eq!(t.read(reg::SR, Tick(5)) & 2, 0);
    t.sync(Tick(6));
    assert_eq!(t.read(reg::SR, Tick(6)) & 2, 2);
}

#[test]
fn counter_above_arr_rolls_over_without_update_and_matches_compare() {
    for (id, max) in [(TimId::Nine, 0xffff), (TimId::Five, u32::MAX)] {
        let mut t = Tim::new(id);
        t.set_clock(true, 1, Tick(0));
        t.write(reg::ARR, 3, !0, Tick(0));
        t.write(reg::CCR1, max, !0, Tick(0));
        t.write(reg::DIER, 3, !0, Tick(0));
        t.write(reg::CNT, max - 1, !0, Tick(0));
        t.write(reg::CR1, 1, !0, Tick(0));
        assert_eq!(t.next_event(), Some(Tick(1)));
        t.sync(Tick(1));
        assert_eq!(t.read(reg::CNT, Tick(1)), max);
        assert_eq!(t.read(reg::SR, Tick(1)) & 3, 2);
        t.write(reg::SR, 0, !0, Tick(1));
        assert_eq!(t.next_event(), Some(Tick(6)));
        t.sync(Tick(2));
        assert_eq!(t.read(reg::CNT, Tick(2)), 0);
        assert_eq!(t.read(reg::SR, Tick(2)) & 1, 0);
        t.sync(Tick(5));
        assert_eq!(t.read(reg::CNT, Tick(5)), 3);
        t.sync(Tick(6));
        assert_eq!(t.read(reg::CNT, Tick(6)), 0);
        assert_eq!(t.read(reg::SR, Tick(6)) & 1, 1);
    }
}

#[test]
fn lowering_arr_below_cnt_waits_for_counter_width_rollover() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 0xffff, !0, Tick(0));
    t.write(reg::CNT, 0xfffe, !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    t.write(reg::ARR, 1, !0, Tick(0));
    t.sync(Tick(2));
    assert_eq!(t.read(reg::CNT, Tick(2)), 0);
    assert_eq!(t.read(reg::SR, Tick(2)) & 1, 0);
    t.sync(Tick(4));
    assert_eq!(t.read(reg::CNT, Tick(4)), 0);
    assert_eq!(t.read(reg::SR, Tick(4)) & 1, 1);
}

#[test]
fn compare_update_opm_and_rc_w0() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 3, !0, Tick(0));
    t.write(reg::CCR2, 2, !0, Tick(0));
    t.write(reg::DIER, 1 | (1 << 2), !0, Tick(0));
    t.write(reg::CR1, 1 | (1 << 3), !0, Tick(0));
    assert_eq!(t.next_event(), Some(Tick(2)));
    t.sync(Tick(2));
    assert_ne!(t.read(reg::SR, Tick(2)) & (1 << 2), 0);
    t.write(reg::SR, !(1 << 2), !0, Tick(2));
    assert_eq!(t.read(reg::SR, Tick(2)) & (1 << 2), 0);
    t.sync(Tick(4));
    assert_ne!(t.read(reg::SR, Tick(4)) & 1, 0);
    assert_eq!(t.read(reg::CR1, Tick(4)) & 1, 0);
}

#[test]
fn pwr_gate_reset_and_ready() {
    let mut b = Stm32f411Bus::new(None);
    let base = 0x4000_7000;
    assert_eq!(b.read32(&(), base).unwrap(), 0);
    b.write32(&(), 0x4002_3840, 1 << 28).unwrap();
    b.write32(&(), base, (1 << 14) | (1 << 8)).unwrap();
    assert_eq!(
        b.read32(&(), base).unwrap() & ((1 << 14) | (1 << 8)),
        (1 << 14) | (1 << 8)
    );
    assert_eq!(b.read32(&(), base + 4).unwrap() & (1 << 14), 0);
    b.write32(&(), 0x4002_3820, 1 << 28).unwrap();
    b.write32(&(), 0x4002_3820, 0).unwrap();
    assert_eq!(b.read32(&(), base).unwrap(), 0x8000);
}

#[test]
fn apb_timer_clock_doubles_and_reanchors_on_ratio_change() {
    let mut b = Stm32f411Bus::new(None);
    let base = TimId::Nine.base();
    b.write32(&(), 0x4002_3844, 1 << 16).unwrap();
    b.write32(&(), base + reg::ARR, 100).unwrap();
    b.write32(&(), base + reg::CR1, 1).unwrap();
    b.set_now(Tick(4));
    assert_eq!(b.read32(&(), base + reg::CNT).unwrap(), 4);
    b.write32(&(), 0x4002_3808, 4 << 13).unwrap();
    b.set_now(Tick(8));
    assert_eq!(b.read32(&(), base + reg::CNT).unwrap(), 8);
    b.write32(&(), 0x4002_3808, 5 << 13).unwrap();
    b.set_now(Tick(12));
    assert_eq!(b.read32(&(), base + reg::CNT).unwrap(), 10);
    b.write32(&(), 0x4002_388c, 1 << 24).unwrap();
    b.set_now(Tick(16));
    assert_eq!(b.read32(&(), base + reg::CNT).unwrap(), 14);
    b.write32(&(), 0x4002_3808, 6 << 13).unwrap();
    b.set_now(Tick(20));
    assert_eq!(b.read32(&(), base + reg::CNT).unwrap(), 16);
}

#[test]
fn embassy_gp16_sequence_sets_flags_at_exact_ticks() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::PSC, 3, !0, Tick(0));
    t.write(reg::ARR, 0xffff, !0, Tick(0));
    t.write(reg::CR1, 1 << 2, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    t.write(reg::CR1, 0, !0, Tick(0));
    t.write(reg::CCR1, 0x8000, !0, Tick(0));
    t.write(reg::CCR2, 5, !0, Tick(0));
    t.write(reg::DIER, 1 | (1 << 1) | (1 << 2), !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    assert_eq!(t.next_event(), Some(Tick(20)));
    t.sync(Tick(19));
    assert_eq!(t.read(reg::SR, Tick(19)) & 4, 0);
    t.sync(Tick(20));
    assert_ne!(t.read(reg::SR, Tick(20)) & 4, 0);
    t.write(reg::SR, !4, !0, Tick(20));
    assert_eq!(t.next_event(), Some(Tick(0x8000 * 4)));
    t.sync(Tick(0x8000 * 4));
    assert_ne!(t.read(reg::SR, Tick(0x8000 * 4)) & 2, 0);
    t.sync(Tick(0x10000 * 4));
    assert_ne!(t.read(reg::SR, Tick(0x10000 * 4)) & 1, 0);
}

#[test]
fn tim1_repetition_defers_update_flag() {
    let mut t = Tim::new(TimId::One);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 1, !0, Tick(0));
    t.write(reg::RCR, 1, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    t.write(reg::SR, 0, !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    t.sync(Tick(2));
    assert_eq!(t.read(reg::SR, Tick(2)) & 1, 0);
    t.sync(Tick(4));
    assert_ne!(t.read(reg::SR, Tick(4)) & 1, 0);
}

#[test]
fn tim5_counter_is_32_bit_and_tim9_is_16_bit() {
    for (id, mask) in [(TimId::Five, u32::MAX), (TimId::Nine, 0xffff)] {
        let mut t = Tim::new(id);
        t.set_clock(true, 1, Tick(0));
        t.write(reg::ARR, mask, !0, Tick(0));
        t.write(reg::CNT, mask - 1, !0, Tick(0));
        t.write(reg::CR1, 1, !0, Tick(0));
        t.sync(Tick(1));
        assert_eq!(t.read(reg::CNT, Tick(1)), mask);
        t.sync(Tick(2));
        assert_eq!(t.read(reg::CNT, Tick(2)), 0);
    }
}

#[test]
fn shared_irq_sources_and_unsupported_modes() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), 0x4002_3844, (1 << 0) | (1 << 16)).unwrap();
    for id in [TimId::One, TimId::Nine] {
        b.write32(&(), id.base() + reg::DIER, 1).unwrap();
        b.write32(&(), id.base() + reg::EGR, 1).unwrap();
    }
    assert!(b.tim_irq(24));
    assert!(b.tim_irq(25));
    assert!(!b.tim_irq(27));
    b.write32(&(), TimId::Nine.base() + reg::SR, 0).unwrap();
    assert!(!b.tim_irq(24));
    assert!(b.tim_irq(25));
    b.write32(&(), TimId::One.base() + reg::CR1, 1 << 4)
        .unwrap();
    assert!(b.take_unsupported().is_none());
    b.write32(&(), TimId::One.base() + reg::CR1, 0).unwrap();
    b.write32(&(), TimId::One.base() + reg::DIER, 1 << 13)
        .unwrap();
    assert!(b.take_unsupported().is_none());
}

#[test]
fn arr_and_compare_preloads_transfer_only_on_update() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 3, !0, Tick(0));
    t.write(reg::CCMR1, 1 << 3, !0, Tick(0));
    t.write(reg::CCR1, 2, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    t.write(reg::SR, 0, !0, Tick(0));
    t.write(reg::CR1, 1 | (1 << 7), !0, Tick(0));
    t.write(reg::ARR, 7, !0, Tick(0));
    t.write(reg::CCR1, 6, !0, Tick(0));
    t.sync(Tick(2));
    assert_ne!(t.read(reg::SR, Tick(2)) & 2, 0);
    t.write(reg::SR, 0, !0, Tick(2));
    t.sync(Tick(4));
    assert_ne!(t.read(reg::SR, Tick(4)) & 1, 0);
    t.write(reg::SR, 0, !0, Tick(4));
    t.sync(Tick(9));
    assert_eq!(t.read(reg::SR, Tick(9)) & 3, 0);
    t.sync(Tick(10));
    assert_eq!(t.read(reg::SR, Tick(10)) & 2, 2);
    t.sync(Tick(12));
    assert_eq!(t.read(reg::CNT, Tick(12)), 0);
}

#[test]
fn cnt_write_keeps_prescaler_phase() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::PSC, 3, !0, Tick(0));
    t.write(reg::ARR, 100, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    t.sync(Tick(2));
    t.write(reg::CNT, 20, !0, Tick(2));
    t.sync(Tick(3));
    assert_eq!(t.read(reg::CNT, Tick(3)), 20);
    t.sync(Tick(4));
    assert_eq!(t.read(reg::CNT, Tick(4)), 21);
}

#[test]
fn deadline_accounts_for_prescaler_transfer_at_overflow() {
    let mut t = Tim::new(TimId::Nine);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::ARR, 3, !0, Tick(0));
    t.write(reg::CCR1, 2, !0, Tick(0));
    t.write(reg::CNT, 3, !0, Tick(0));
    t.write(reg::PSC, 3, !0, Tick(0));
    t.write(reg::DIER, 1 << 1, !0, Tick(0));
    t.write(reg::CR1, 1, !0, Tick(0));
    assert_eq!(t.next_event(), Some(Tick(9)));
}

#[test]
fn hal_tim5_one_pulse_delay_stops_at_update_tick() {
    let mut t = Tim::new(TimId::Five);
    t.set_clock(true, 1, Tick(0));
    t.write(reg::PSC, 83, !0, Tick(0));
    t.write(reg::ARR, 9, !0, Tick(0));
    t.write(reg::CR1, 1 << 2, !0, Tick(0));
    t.write(reg::EGR, 1, !0, Tick(0));
    t.write(reg::CR1, 1 << 3 | 1, !0, Tick(0));
    assert_eq!(t.next_event(), Some(Tick(840)));
    t.sync(Tick(839));
    assert_ne!(t.read(reg::CR1, Tick(839)) & 1, 0);
    t.sync(Tick(840));
    assert_eq!(t.read(reg::CR1, Tick(840)) & 1, 0);
    assert_ne!(t.read(reg::SR, Tick(840)) & 1, 0);
}

#[test]
fn all_timer_irq_lines_follow_enabled_flags() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), 0x4002_3840, 0b1111).unwrap();
    b.write32(&(), 0x4002_3844, (1 << 0) | (0b111 << 16))
        .unwrap();
    for (id, irq) in [
        (TimId::Nine, 24),
        (TimId::Ten, 25),
        (TimId::Eleven, 26),
        (TimId::Two, 28),
        (TimId::Three, 29),
        (TimId::Four, 30),
        (TimId::Five, 50),
    ] {
        b.write32(&(), id.base() + reg::DIER, 1).unwrap();
        b.write32(&(), id.base() + reg::EGR, 1).unwrap();
        assert!(b.tim_irq(irq), "{id:?} IRQ {irq}");
        b.write32(&(), id.base() + reg::SR, 0).unwrap();
        if irq != 25 {
            assert!(!b.tim_irq(irq));
        }
    }
    b.write32(&(), TimId::One.base() + reg::DIER, 1 << 1)
        .unwrap();
    b.write32(&(), TimId::One.base() + reg::EGR, 1 << 1)
        .unwrap();
    assert!(b.tim_irq(27));
}

#[test]
fn software_break_trigger_and_commutation_flags_gate_their_irq_lines() {
    for (id, egr_bit, irq) in [
        (TimId::One, 7, 24),
        (TimId::One, 6, 26),
        (TimId::One, 5, 26),
        (TimId::Two, 6, 28),
        (TimId::Three, 6, 29),
        (TimId::Four, 6, 30),
        (TimId::Five, 6, 50),
        (TimId::Nine, 6, 24),
    ] {
        let mut b = Stm32f411Bus::new(None);
        b.write32(&(), 0x4002_3840, 0b1111).unwrap();
        b.write32(&(), 0x4002_3844, (1 << 0) | (0b111 << 16))
            .unwrap();
        let flag = 1 << egr_bit;
        b.write32(&(), id.base() + reg::EGR, flag).unwrap();
        assert_eq!(
            b.read32(&(), id.base() + reg::SR).unwrap() & flag,
            flag,
            "{id:?}"
        );
        assert!(!b.tim_irq(irq), "{id:?} disabled source");
        b.write32(&(), id.base() + reg::DIER, flag).unwrap();
        assert!(b.tim_irq(irq), "{id:?} enabled source");
        for other in [24, 25, 26, 27, 28, 29, 30, 50] {
            if other != irq {
                assert!(!b.tim_irq(other), "{id:?} source {egr_bit} on IRQ {other}");
            }
        }
        b.write32(&(), id.base() + reg::SR, !flag).unwrap();
        assert_eq!(b.read32(&(), id.base() + reg::SR).unwrap() & flag, 0);
        assert!(!b.tim_irq(irq), "{id:?} cleared source");
    }
}

#[test]
fn tim10_and_tim11_have_no_software_trigger_flag() {
    for id in [TimId::Ten, TimId::Eleven] {
        let mut t = Tim::new(id);
        t.write(reg::DIER, 1 << 6, !0, Tick(0));
        t.write(reg::EGR, 1 << 6, !0, Tick(0));
        assert_eq!(t.read(reg::SR, Tick(0)) & (1 << 6), 0);
        assert!(!t.irq());
    }
}

#[test]
fn tim1_shared_lines_or_each_timer_source() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), 0x4002_3844, (1 << 0) | (0b111 << 16))
        .unwrap();
    for (tim1_flag, other, irq) in [
        (1 << 7, TimId::Nine, 24),
        (1, TimId::Ten, 25),
        (1 << 6, TimId::Eleven, 26),
        (1 << 5, TimId::Eleven, 26),
    ] {
        b.write32(&(), TimId::One.base() + reg::DIER, tim1_flag)
            .unwrap();
        b.write32(&(), other.base() + reg::DIER, 1).unwrap();
        b.write32(&(), TimId::One.base() + reg::EGR, tim1_flag)
            .unwrap();
        b.write32(&(), other.base() + reg::EGR, 1).unwrap();
        assert!(b.tim_irq(irq));
        b.write32(&(), other.base() + reg::SR, 0).unwrap();
        assert!(b.tim_irq(irq), "TIM1 source {tim1_flag:#x}");
        b.write32(&(), other.base() + reg::EGR, 1).unwrap();
        b.write32(&(), TimId::One.base() + reg::SR, 0).unwrap();
        assert!(b.tim_irq(irq), "shared source {other:?}");
        b.write32(&(), other.base() + reg::SR, 0).unwrap();
        assert!(!b.tim_irq(irq));
    }
}

#[test]
fn tim1_software_events_reach_nvic_lines_at_system_boundary() {
    use mimop_stm32f4::system::Stm32f411System;

    for (flag, irq) in [(1 << 7, 24), (1 << 6, 26), (1 << 5, 26)] {
        let mut s = Stm32f411System::new(None);
        let mut image = [0; 16];
        image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
        for instruction in image[8..].as_chunks_mut::<2>().0 {
            instruction.copy_from_slice(&0xbf00u16.to_le_bytes());
        }
        s.bus_mut().load_flash(0, &image);
        s.reset().unwrap();
        s.cpu_write32(0x4002_3844, 1).unwrap();
        s.cpu_write32(TimId::One.base() + reg::DIER, flag).unwrap();
        s.cpu_write32(TimId::One.base() + reg::EGR, flag).unwrap();
        assert!(s.step_one());
        assert_ne!(s.snapshot().scs.nvic_line[irq / 32] & (1 << (irq % 32)), 0);
        assert_ne!(
            s.snapshot().scs.nvic_pending[irq / 32] & (1 << (irq % 32)),
            0
        );
        s.cpu_write32(TimId::One.base() + reg::SR, !flag).unwrap();
        assert!(s.step_one());
        assert_eq!(s.snapshot().scs.nvic_line[irq / 32] & (1 << (irq % 32)), 0);
    }
}

// RM0383 §§12.3.2–3, 12.4.1. CMS qualifies CC flags independently of UEV.
#[test]
fn directional_matches_and_repeated_one_pulse() {
    for (mode, first, stop) in [(16, 3, 12), (32, 8, 10), (64, 2, 10), (96, 2, 10)] {
        let mut t = Tim::new(TimId::One);
        t.set_clock(true, 1, Tick(0));
        for (r, v) in [
            (reg::CR1, mode | 8),
            (reg::ARR, 5),
            (reg::CCR1, 2),
            (reg::RCR, 1),
            (reg::EGR, 1),
            (reg::SR, 0),
            (reg::DIER, 3),
            (reg::CR1, mode | 9),
        ] {
            assert_eq!(t.write(r, v, !0, Tick(0)), None);
        }
        assert_eq!(t.next_event(), Some(Tick(first)));
        t.sync(Tick(first));
        assert_eq!(t.peek(reg::SR) & 3, 2);
        t.sync(Tick(stop - 1));
        assert_eq!(t.peek(reg::CR1) & 1, 1);
        t.sync(Tick(stop));
        assert_eq!(t.peek(reg::CR1) & 1, 0);
        assert_eq!(t.peek(reg::SR) & 1, 1);
    }
}

// RM0383 §12.3.2. Splitting elapsed clocks cannot change the counter phase.
#[test]
fn directional_batch_matches_single_ticks() {
    let mut seed = 123u32;
    for i in 0..128 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut t = Tim::new(TimId::One);
        t.set_clock(true, 2, Tick(0));
        let mode = [16, 32, 64, 96][i % 4];
        for (r, v) in [
            (reg::CR1, mode),
            (reg::ARR, 1 + seed % 23),
            (reg::CCR1, seed % 13),
            (reg::CCMR1, 0x30),
            (reg::PSC, seed % 5),
            (reg::RCR, seed % 7),
            (reg::EGR, 1),
            (reg::SR, 0),
            (reg::CR1, mode | 1),
        ] {
            t.write(r, v, !0, Tick(0));
        }
        let mut slow = t.clone();
        let end = 500 + u64::from(seed % 2000);
        for tick in 1..=end {
            slow.sync(Tick(tick));
        }
        t.sync(Tick(end));
        assert_eq!(slow, t);
    }
}

// RM0383 §§12.4.5 and 13.4.5. Out-of-range CCR still sets CCxIF on overflow.
#[test]
fn compare_above_arr_signals_overflow_without_toggling() {
    let mut t = Tim::new(TimId::Two);
    t.set_clock(true, 1, Tick(0));
    for (r, v) in [
        (reg::ARR, 4),
        (reg::CCR1, 7),
        (reg::DIER, 2),
        (reg::CCMR1, 48),
        (reg::CCER, 1),
        (reg::CR1, 1),
    ] {
        t.write(r, v, !0, Tick(0));
    }
    assert_eq!(t.next_event(), Some(Tick(5)));
    t.sync(Tick(5));
    assert_ne!(t.peek(reg::SR) & 2, 0);
    assert_eq!(t.output(0), Some(false));
}
