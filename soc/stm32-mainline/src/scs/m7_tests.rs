use super::{tests::TestChip, *};
use mimop_core::bus::MockBus;
use mimop_cortex_m::mainline::{CortexM7, execute::execute_one};

type M7 = Scs<TestChip<CortexM7r1p1Scs, 16>>;
const CCR: u32 = BASE + 0xd14;
const CCSIDR: u32 = BASE + 0xd80;
const CSSELR: u32 = BASE + 0xd84;

#[test]
fn reset_and_read_only_registers() {
    let mut scs = M7::new();
    for (offset, reset) in [
        (0x008, 0),
        (0xd14, 0x0004_0200),
        (0xd28, 0),
        (0xd2c, 0),
        (0xd34, 0),
        (0xd38, 0),
        (0xd84, 0),
        (0xd88, 0),
        (0xf34, 0xc000_0000),
        (0xf38, 0),
        (0xf3c, 0),
        (0xf90, 0x39),
        (0xf94, 0x41),
        (0xf98, 0xb),
        (0xf9c, 0),
        (0xfa0, 0x800),
    ] {
        assert_eq!(scs.read(BASE + offset), Ok(reset), "{offset:#x}");
    }
    for (offset, reset) in [
        (0xd00, 0x411f_c271),
        (0xd3c, 0),
        (0xd78, 0x0900_0003),
        (0xd7c, 0x8303_c003),
        (0xd80, 0xf00f_e019),
        (0xf40, 0x1011_0221),
        (0xf44, 0x1200_0011),
        (0xf48, 0x40),
        (0xfa8, 0),
    ] {
        assert_eq!(scs.read(BASE + offset), Ok(reset));
        scs.write(BASE + offset, !reset).unwrap();
        assert_eq!(scs.read(BASE + offset), Ok(reset));
    }
    assert_eq!(scs.take_unsupported(), None);
}

#[test]
fn cmsis_cache_enable_uses_reported_geometry() {
    let mut scs = M7::new();
    let mut cpu = CpuState::<CortexM7>::default();
    let mut code = MockBus::new(0, 4);
    code.load(0, &[0xbf, 0xf3, 0x4f, 0x8f]); // DSB SY
    for selector in 2..16 {
        scs.write(CSSELR, 0xffff_fff0 | selector).unwrap();
        assert_eq!(scs.read(CSSELR), Ok(selector));
        assert_eq!(scs.read(CCSIDR), Ok(0));
    }
    for (selector, id, sets, ways) in [(0, 0xf00f_e019, 128, 4), (1, 0xf01f_e009, 256, 2)] {
        scs.write(CSSELR, selector).unwrap();
        cpu.set_pc(0);
        execute_one(&mut cpu, &mut code, &()).unwrap();
        let cache = scs.read(CCSIDR).unwrap();
        assert_eq!(cache, id);
        let last_set = (cache >> 13) & 0x7fff;
        let last_way = (cache >> 3) & 0x3ff;
        assert_eq!(
            (last_set + 1, last_way + 1, 16 << (cache & 7)),
            (sets, ways, 32)
        );
        if selector == 0 {
            for set in (0..=last_set).rev() {
                for way in (0..=last_way).rev() {
                    for offset in [0xf60, 0xf6c, 0xf74] {
                        scs.write(BASE + offset, (set << 5) | (way << 30)).unwrap();
                    }
                }
            }
        } else {
            scs.write(BASE + 0xf50, 0).unwrap();
        }
        scs.write(CCR, scs.ccr() | (1 << (16 + selector))).unwrap();
        assert_eq!(
            scs.read(CCR),
            Ok(if selector == 0 { 0x50200 } else { 0x70200 })
        );
    }
    scs.write(CCR, 0x21b).unwrap();
    assert_eq!(scs.read(CCR), Ok(0x4021b));
    assert_eq!(scs.take_unsupported(), None);
    scs.write(CCR, 0x300).unwrap();
    assert_eq!(scs.take_unsupported(), None);
    assert_eq!(scs.ccr() & 0x100, 0x100);
    scs.write(CCR, 0).unwrap();
    assert_eq!(scs.take_unsupported(), Some("unsupported: CCR.STKALIGN=0"));
}

#[test]
fn maintenance_preserves_fp_cache_and_interrupt_state() {
    let mut scs = M7::new();
    scs.write(CSSELR, 1).unwrap();
    scs.write(CCR, 0x70200).unwrap();
    scs.write(BASE + 0xf3c, u32::MAX).unwrap();
    scs.nvic.write(BASE + 0xf00, 3).unwrap();
    for offset in [
        0xf50, 0xf58, 0xf5c, 0xf60, 0xf64, 0xf68, 0xf6c, 0xf70, 0xf74, 0xf78,
    ] {
        assert_eq!(scs.read(BASE + offset), Ok(0));
        let value = if matches!(offset, 0xf60 | 0xf6c | 0xf74) {
            0xc000_0fe0
        } else {
            u32::MAX
        };
        scs.write(BASE + offset, value).unwrap();
        assert_eq!(scs.read(BASE + offset), Ok(0));
    }
    assert!(scs.nvic.is_pending(3));
    assert_eq!(scs.read(CCSIDR), Ok(0xf01f_e009));
    assert_eq!(scs.ccr(), 0x70200);
    assert_eq!(scs.read(BASE + 0xf3c), Ok(0x07c0_0000));
    assert_eq!(scs.take_unsupported(), None);
}

#[test]
fn control_masks_and_unsupported_disable() {
    let mut scs = M7::new();
    for (offset, expected) in [
        (0x008, 0x1fff_fc04),
        (0xf90, 0x3f),
        (0xf94, 0x47),
        (0xf98, 0xb),
        (0xf9c, 7),
        (0xfa0, 0xffff),
    ] {
        scs.write(BASE + offset, u32::MAX).unwrap();
        assert_eq!(scs.read(BASE + offset), Ok(expected));
    }
    assert_eq!(scs.take_unsupported(), None);
    for (offset, fixed) in [(0xf90, 0x39), (0xf94, 0x41), (0xf98, 0xb)] {
        scs.write(BASE + offset, 1).unwrap();
        assert_eq!(scs.read(BASE + offset), Ok(fixed));
        assert_eq!(scs.take_unsupported(), None);
    }
    for (offset, name) in [(0xf90, "ITCMCR"), (0xf94, "DTCMCR"), (0xf98, "AHBPCR")] {
        scs.write(BASE + offset, 0).unwrap();
        assert!(scs.has_control_request());
        assert!(scs.take_unsupported().unwrap().contains(name));
        assert_eq!(scs.read(BASE + offset).unwrap() & 1, 1);
    }
}

#[test]
fn mpu_registers() {
    let mut s = M7::new();
    assert_eq!(s.read(BASE + 0xd90), Ok(4096));
    s.write(BASE + 0xda4, 0x2400001f).unwrap();
    s.write(BASE + 0xdb8, 0x03000009).unwrap();
    assert_eq!(s.read(BASE + 0xd98), Ok(15));
    assert_eq!(s.read(BASE + 0xd9c), Ok(0x2400000f));
    assert_eq!(s.read(BASE + 0xda0), Ok(0x03000009));
    s.write(BASE + 0xd98, 16).unwrap();
    assert!(s.take_unsupported().unwrap().contains("RNR"));
    let mut f4 = Scs::<TestChip<CortexM4r0p1Scs>>::new();
    assert!(f4.write(BASE + 0xd94, 5).is_err());
    assert!(f4.read(BASE + 0xd94).is_err());
    let mut raz = Scs::<TestChip<CortexM3r1p1Scs, 0, true>>::new();
    raz.write(BASE + 0xd94, 5).unwrap();
    assert_eq!(raz.read(BASE + 0xd94), Ok(0));
}

#[test]
fn lazy_fp_entry_and_pop() {
    let mut scs = M7::new();
    let mut cpu = CpuState::<CortexM7>::default();
    scs.write(BASE + 0xd88, u32::MAX).unwrap();
    assert_eq!(scs.read(BASE + 0xd88), Ok(0x00f0_0000));
    cpu.set_control(4);
    let (lazy, capture) = CortexM7r1p1Scs::prepare_entry(&cpu, &scs, 256);
    assert!(lazy);
    CortexM7r1p1Scs::finish_entry(&mut scs, capture, Some(0x2000_0100));
    assert_eq!(scs.read(BASE + 0xf38), Ok(0x2000_0100));
    assert_eq!(scs.fpccr(), 0xc000_0019);
    let mut pop = CortexM7r1p1Scs::begin_pop(&scs);
    assert!(pop.lspact());
    pop.set_lspact(false);
    CortexM7r1p1Scs::finish_pop(&mut scs, pop);
    assert_eq!(scs.fpccr(), 0xc000_0018);
}

#[test]
fn vtor_mask_depends_on_core() {
    let mut m7 = M7::new();
    let mut m4 = Scs::<TestChip<CortexM4r0p1Scs>>::new();
    for value in [0x2400_0080, u32::MAX] {
        m7.write(BASE + 0xd08, value).unwrap();
        m4.write(BASE + 0xd08, value).unwrap();
        assert_eq!(m7.read(BASE + 0xd08), Ok(value & 0xffff_ff80));
        assert_eq!(m4.read(BASE + 0xd08), Ok(value & 0x3fff_fe00));
    }
}

#[test]
fn set_way_rejects_non_l1_and_reserved_bits() {
    let mut scs = M7::new();
    for offset in [0xf60, 0xf6c, 0xf74] {
        for value in [2, 4, 8, 1, 16, 1 << 12, 1 << 29] {
            scs.write(BASE + offset, value).unwrap();
            assert!(
                scs.take_unsupported()
                    .unwrap()
                    .contains(if value & 14 != 0 { "level" } else { "reserved" })
            );
        }
    }
}

#[test]
fn rasr_halfwords_preserve_other_fields() {
    let mut s = M7::new();
    s.write_lane(BASE + 0xdba, 2, 0x1304).unwrap();
    s.write_lane(BASE + 0xda0, 2, 0x870f).unwrap();
    assert_eq!(s.read(BASE + 0xdb0), Ok(0x1304_870f));
    assert_eq!(s.read_lane(BASE + 0xdaa, 2), Ok(0x1304));
}

#[test]
fn fault_address_tracks_latest_precise_fault() {
    let mut s = M7::new();
    s.latch_fault(1 << 9, Some(0x2000_0000), false);
    s.latch_fault(0x82, Some(0x2400_0000), false);
    assert_eq!(s.read(BASE + 0xd28), Ok(0x282));
    assert_eq!(s.read(BASE + 0xd34), Ok(0x2400_0000));
    s.latch_fault(1 << 9, Some(0x2000_0020), false);
    assert_eq!(s.read(BASE + 0xd28), Ok(0x8202));
    assert_eq!(s.read(BASE + 0xd38), Ok(0x2000_0020));
}

#[test]
fn mpu_limits_preserve_unsupported_halt_priority() {
    let mut s = M7::new();
    s.write(BASE + 0xd9c, 0x2400_0800).unwrap();
    s.write(BASE + 0xda0, 0x0300_0017).unwrap();
    s.write(BASE + 0xd94, 5).unwrap();
    assert_eq!(s.take_unsupported(), None);
    assert!(s.has_control_request());
    assert!(!s.take_op_limits().is_empty());
    assert!(!s.has_control_request());

    s.write(BASE + 0xd94, 5).unwrap();
    s.write(BASE + 0xd98, 16).unwrap();
    s.write(BASE + 0xd94, 5).unwrap();
    assert_eq!(s.take_op_limits().len(), 2);
    assert!(s.take_unsupported().unwrap().contains("RNR"));
}
