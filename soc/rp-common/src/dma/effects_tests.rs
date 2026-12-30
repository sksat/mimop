use super::*;

fn effects<const N: usize>() {
    let map = reg_map::<N>();
    let ctrl = 1 | (63 << map.treq_shift);
    let sniff = map.abort_offset - 16;
    let mut d = DmaControllerN::<N>::new();
    let mut set = |off, v| d.write_reg(off, v, WriteKind::Normal);
    set(0, 0x1c);
    set(4, 0xfc);
    set(8, 4);
    set(
        12,
        ctrl | 8 | 16 | map.incr_write_bit | (3 << (map.chain_shift - 5)) | (map.irq_quiet_bit * 6),
    );
    set(sniff, 1 | 512);
    set(sniff + 4, u32::MAX);
    assert_eq!(d.process_data(0, 0x12345678), 0x78563412);
    assert_eq!(d.read_reg(sniff + 4), 0xad37d056);
    d.commit_transfer(0);
    assert_eq!((d.read_reg(0), d.read_reg(4)), (0x18, 0x100));
    d.write_reg(sniff, 0xc00, WriteKind::Set);
    assert_eq!(d.read_reg(sniff + 4), !0xad37d056u32.reverse_bits());
    d.write_reg(16, ctrl | (map.irq_quiet_bit * 4), WriteKind::Normal);
    for (mode, seed, want) in [
        (0, 0xffff_ffff, 0x0376_e6e7),
        (1, 0xffff_ffff, (!0xcbf43926u32).reverse_bits()),
        (2, 0xffff, 0x29b1),
        (3, 0xffff, 0x89f6),
        (14, 0, 1),
        (15, 0, 477),
    ] {
        d.write_reg(sniff, 1 | (mode << 5), WriteKind::Normal);
        d.write_reg(sniff + 4, seed, WriteKind::Normal);
        for &v in b"123456789" {
            d.process_data(0, v.into());
        }
        assert_eq!(d.read_reg(sniff + 4), want, "mode {mode}");
    }
}
#[test]
fn ring_swap_and_sniffer() {
    effects::<12>();
    effects::<16>();
}

#[test]
fn priority_rounds() {
    let mut d = DmaController::new();
    for i in 0..4 {
        d.write_reg(i * 64, i, WriteKind::Normal);
        d.write_reg(i * 64 + 8, 8, WriteKind::Normal);
        d.write_reg(
            i * 64 + 12,
            1 | (63 << 15) | if i % 2 == 1 { 2 } else { 0 },
            WriteKind::Normal,
        );
    }
    for expected in [1, 3, 0, 1, 3, 2, 1, 3, 0] {
        assert_eq!(d.step(0).unwrap().read_addr, expected);
    }
}

#[test]
fn timers_drop_old_credit() {
    for i in 0..4 {
        let mut d = DmaControllerN::<16>::new();
        d.write_reg(0x440 + 4 * i, 0x20005, WriteKind::Normal);
        d.write_reg(8, 2, WriteKind::Normal);
        d.write_reg(12, 1 | ((59 + i) << 17), WriteKind::Normal);
        for tick in 0..10 {
            d.sample_timers(Tick(tick));
        }
        assert_eq!(d.read_reg(0x800), 4);
        d.commit_transfer(0);
        d.commit_transfer(0);
        d.write_reg(0x450, 1, WriteKind::Normal);
        assert_eq!(d.read_reg(0x800), 0);
        for tick in 10..15 {
            d.sample_timers(Tick(tick));
            assert_eq!(d.step(0).is_some(), matches!(tick, 12 | 14));
        }
    }
}

#[test]
fn endless_and_reverse() {
    let mut d = DmaControllerN::<16>::new();
    d.write_reg(8, 0xf0000001, WriteKind::Normal);
    d.write_reg(12, 1 | 8 | 16 | 32 | 128 | (63 << 17), WriteKind::Normal);
    for _ in 0..4 {
        d.step(0).unwrap();
    }
    assert_eq!(d.read_reg(0), 0xfffffff0);
    assert_eq!(d.read_reg(4), 32);
    assert_eq!(d.read_reg(8), 0xf0000001);
}

#[test]
fn control_aliases_refresh_classification() {
    fn check<const N: usize>() {
        let map = reg_map::<N>();
        let mut d = DmaControllerN::<N>::new();
        let ctrl = 1 | (63 << map.treq_shift);
        d.write_reg(CH_TRANS_COUNT, 4, WriteKind::Normal);
        d.write_reg(CH_CTRL_TRIG, ctrl, WriteKind::Normal);
        for off in [CH_AL1_CTRL, CH_AL2_CTRL, CH_AL3_CTRL, CH_CTRL_TRIG] {
            assert!(d.can_inline());
            d.write_reg(off, 2, WriteKind::Set);
            assert!(!d.can_inline());
            d.write_reg(off, 2, WriteKind::Clr);
        }
        assert!(d.can_inline());
    }
    check::<12>();
    check::<16>();
}

#[test]
fn mode_is_classified_when_the_reload_is_triggered() {
    let mut d = DmaControllerN::<16>::new();
    d.write_reg(CH_AL1_CTRL, 1 | (63 << 17), WriteKind::Normal);
    d.write_reg(CH_AL1_TRANS_COUNT_TRIG, 1, WriteKind::Normal);
    d.write_reg(CH_TRANS_COUNT, 0xf000_0001, WriteKind::Normal);
    assert!(d.can_inline());
    d.commit_transfer(0);
    d.write_reg(CH_AL3_READ_ADDR_TRIG, 4, WriteKind::Normal);
    assert!(!d.can_inline());
}

// RP2040 §2.5.3.2, RP2350 §12.6.4.2 and DBG_CTDREQ.
#[test]
fn wrap_credits_survive_contention() {
    fn check<const N: usize>(source: u32, shift: u32) {
        let mut d = DmaControllerN::<N>::new();
        let ctrl = 1 | (source << shift);
        d.write_reg(16, ctrl, WriteKind::Normal);
        d.pwm_wrap(1);
        assert_eq!(d.read_reg(0x800), 1);
        d.write_reg(reg_map::<N>().abort_offset, 1, WriteKind::Normal);
        d.settle();
        assert_eq!(d.read_reg(0x800), 0);
        d.pwm_wrap(1);
        d.write_reg(8, 100, WriteKind::Normal);
        d.write_reg(12, ctrl, WriteKind::Normal);
        assert_eq!(d.read_reg(0x800), 0);
        for _ in 0..80 {
            d.pwm_wrap(1);
        }
        assert_eq!(d.read_reg(0x800), 63);
        assert!(d.step(0).is_some());
        assert_eq!(d.read_reg(0x800), 62);
        d.write_reg(reg_map::<N>().abort_offset, 1, WriteKind::Normal);
        d.settle();
        d.settle();
        assert_eq!(d.read_reg(0x800), 0);
    }
    check::<12>(24, 15);
    check::<16>(32, 17);
}
// RP2350 §12.6.6.1–3
#[test]
fn protection_locks_and_first_region_wins() {
    let mut d = DmaControllerN::<16>::new();
    let w = WriteKind::Normal;
    d.write_reg(0x480, 1, w);
    d.write_reg(4, 0, w);
    d.write_reg(0x480, 3, w);
    assert_eq!(d.read_reg(0x480), 5);
    d.write_reg(0x508, 0x107, w);
    d.write_reg(0x510, 0x121, w);
    assert!(!d.mpu_allows(0, 0x11f));
    assert!(d.mpu_allows(0, 0x120));
    d.write_reg(0x4c0, 1, w);
    d.write_reg(0x404, 3, w);
    d.write_reg(0x408, 3, w);
    assert_eq!(d.ints0(), 1);
}

// RP2350 §12.6.6.1 and SECCFG_MISC.
#[test]
fn resource_levels_gate_timer_sniffer_chain_and_irq() {
    let mut d = DmaControllerN::<16>::new();
    let w = WriteKind::Normal;
    d.write_reg(0x480, 4, w);
    d.write_reg(0x480, 3, w);
    assert_eq!(d.read_reg(0x480), 4);
    d.write_reg(0x50, 1 | (63 << 17), w);
    d.write_reg(0x48, 1, w);
    d.write_reg(0x440, 0x10001, w);
    d.write_reg(8, 1, w);
    d.write_reg(12, 1 | (1 << 13) | (59 << 17), w);
    d.sample_timers(Tick(1));
    assert!(d.step(0).is_none());
    d.write_reg(0x4d0, 0, w);
    d.sample_timers(Tick(2));
    assert!(d.step(0).is_some());
    assert!(!d.channel_snapshot(1).busy);
    d.write_reg(0x454, 1 | (1 << 1) | (15 << 5), w);
    d.write_reg(0x50, 1 | (1 << 25) | (63 << 17), w);
    d.process_data(1, 5);
    assert_eq!(d.read_reg(0x458), 0);
    d.write_reg(0x4d0, 3, w);
    d.process_data(1, 5);
    assert_eq!(d.read_reg(0x458), 5);
    assert!(!d.register_allowed(0x500, 2, true));
    assert!(!d.register_allowed(0x40, 2, false));
    assert!(d.register_allowed(0, 2, false));
}
