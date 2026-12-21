use essiun_cortex_m::mainline::pmsav7::{Access::*, Pmsa};
use proptest::prelude::*;
type M = Pmsa<16>;
fn region(m: &mut M, i: u32, base: u32, attr: u32) {
    m.write(12, base | 16 | i).unwrap();
    m.write(16, attr).unwrap();
}
#[test]
fn registers() {
    let mut m = M::default();
    assert_eq!(m.read(0), 4096);
    for i in (4..=40).step_by(4) {
        assert_eq!(m.read(i), 0);
    }
    m.write(20, 0x2000001b).unwrap();
    assert_eq!(m.read(8), 11);
    assert_eq!(m.read(28), 0x2000000b);
    m.write(36, 3).unwrap();
    assert_eq!(m.read(12), 11);
    m.write(40, u32::MAX).unwrap();
    assert_eq!(m.read(24), 0x173fff3f);
    m.write(16, 0x0300000f | 0xc0).unwrap();
    assert_eq!(m.read(16), 0x0300000f);
    m.write(4, !0).unwrap();
    assert_eq!(m.read(4), 7);
    assert!(m.write(8, 16).is_err());
    assert!(Pmsa::<8>::default().write(12, 24).is_err());
}
#[test]
fn invalid() {
    for rasr in [7, 0x04000009] {
        let mut m = M::default();
        m.write(4, 1).unwrap();
        m.write(12, 0).unwrap();
        assert!(m.write(16, rasr).is_err());
    }
    assert!(M::default().write(4, 2).is_err());
}
#[test]
fn permissions() {
    for (ap, rights) in [(0, 0), (1, 3), (2, 7), (3, 15), (5, 1), (6, 5), (7, 5)] {
        let mut m = M::default();
        region(&mut m, 0, 0, ap << 24 | 63);
        m.write(4, 1).unwrap();
        for (a, p, b) in [
            (Read, true, 1),
            (Execute, true, 1),
            (Write, true, 2),
            (Read, false, 4),
            (Write, false, 8),
        ] {
            assert_eq!(m.permits(0, 4, a, p, false), rights & b != 0);
        }
    }
}
#[test]
fn boundaries() {
    let mut m = M::default();
    assert!(m.permits(0, 4, Read, false, false));
    m.write(4, 5).unwrap();
    assert!(m.permits(0, 4, Read, true, false));
    assert!(!m.permits(0, 4, Read, false, false));
    region(&mut m, 0, 0, 0x0300003f);
    region(&mut m, 15, 256, 0x10f);
    assert!(m.permits(255, 33, Read, false, false));
    assert!(!m.permits(287, 2, Read, true, false));
    assert!(!m.permits(250, 300, Read, true, false));
    assert!(m.permits(288, 4, Read, false, true));
    m.write(4, 3).unwrap();
    assert!(!m.permits(288, 4, Read, true, true));
    assert!(!m.permits(u32::MAX, 2, Read, true, false));
    for a in [0xe0000000, 0xe0100000, 0xfffffffe] {
        assert!(!m.permits(a, 2, Execute, true, false));
    }
    region(&mut m, 15, 0, 0x1000003f);
    assert!(m.permits(0xe00ffffc, 4, Read, true, false));
    assert!(!m.permits(0xe0100000, 4, Read, true, false));
}
proptest! {
    #[test]
    fn reference(
        regions in prop::collection::vec(
            (0u32..1024, 4u32..11, any::<u8>(), any::<bool>(), any::<bool>()), 0..17
        ),
        start in 0u32..1024,
        len in 1u32..100,
        op in 0..3usize,
    ) {
        let mut m = M::default();
        m.write(4, 1).unwrap();
        for (i, &(base, size, srd, writable, xn)) in regions.iter().enumerate() {
            let bytes = 2 << size;
            let ap = if writable { 3 } else { 6 };
            let attr = (xn as u32) << 28 | ap << 24 | (srd as u32) << 8 | size << 1 | 1;
            region(&mut m, i as u32, base / bytes * bytes, attr);
        }
        let access = [Read, Write, Execute][op];
        let cold = m.clone();
        for (a, n) in [(start, 1), (start, len), (start | 31, 2), (start, 1)] {
            let expected = (a..a + n).all(|address| {
                regions.iter().rev().find(|&&(base, size, srd, _, _)| {
                    let bytes = 2 << size;
                    let subregion = address % bytes * 8 / bytes;
                    address / bytes == base / bytes && (bytes < 256 || srd & (1 << subregion) == 0)
                }).is_some_and(|&(_, _, _, writable, xn)| [true, writable, !xn][op])
            });
            prop_assert_eq!(m.permits(a, n, access, false, false), expected);
        }
        prop_assert_eq!(&m, &cold);
        region(&mut m, 15, start & !31, 9);
        prop_assert!(!m.permits(start, 1, access, false, false));
    }
}

#[test]
fn default_xn_yields_to_region_permissions() {
    for a in [0x40000000, 0xa0000000, 0xc0000000] {
        let mut m = M::default();
        assert!(!m.permits(a, 2, Execute, true, false));
        m.write(4, 5).unwrap();
        assert!(!m.permits(a, 2, Execute, true, false));
        region(&mut m, 1, a, 0x01000009);
        assert!(m.permits(a, 2, Execute, true, false));
        assert!(!m.permits(a, 2, Execute, false, false));
        assert!(!m.permits(a, 2, Execute, true, true));
        region(&mut m, 1, a, 0x13000009);
        assert!(!m.permits(a, 2, Execute, true, false));
    }
}

#[test]
fn transient_rbar_uses_old_size_until_rasr() {
    let mut m = M::default();
    region(&mut m, 3, 0, 0x0300000f);
    m.write(4, 1).unwrap();
    m.write(20, 0x113).unwrap();
    assert!(m.permits(0x100, 4, Read, true, false));
    m.write(20, 0x133).unwrap();
    assert_eq!(m.read(12), 0x123);
    assert!(m.permits(0x100, 4, Read, true, false));
    assert!(!m.permits(0x200, 4, Read, true, false));
    m.validate().unwrap();
    m.write(4, 1).unwrap();
    m.write(8, 3).unwrap();
    m.write(24, 0x0300000f).unwrap();
    assert!(m.permits(0x100, 4, Read, true, false));
    m.write(24, 0x03000009).unwrap();
    assert!(!m.permits(0x100, 4, Read, true, false));
    assert!(m.permits(0x120, 4, Read, true, false));
}

#[test]
fn alignment_reported_only_at_enabled_commits() {
    let mut m = M::default();
    let expected = vec![(
        "MPU region base not aligned to SIZE".to_owned(),
        "region 5 base 0x48021800, SIZE 4096 B".to_owned(),
    )];
    assert!(m.write(12, 0x48021815).unwrap().is_empty());
    assert!(m.write(16, 0x03000017).unwrap().is_empty());
    assert_eq!(m.write(4, 1).unwrap(), expected);
    assert!(m.write(12, 0x48021000).unwrap().is_empty());
    assert!(m.write(16, 0x03000017).unwrap().is_empty());
    assert!(m.write(12, 0x48021800).unwrap().is_empty());
    for offset in [16, 24, 32, 40] {
        assert_eq!(m.write(offset, 0x03000017).unwrap(), expected);
    }
    assert!(m.write(12, 0x48022816).unwrap().is_empty());
    let both = m.write(16, 0x03000017).unwrap();
    assert_eq!(both.len(), 2);
    assert_eq!(both[0], expected[0]);
    assert_eq!(both[1].1, "region 6 base 0x48022800, SIZE 4096 B");
    assert_eq!(m.write(16, 0).unwrap(), expected);
    m.write(8, 5).unwrap();
    assert!(m.write(16, 0).unwrap().is_empty());
}

#[test]
fn rbar_move_waits_for_replacement_size() {
    for (offset, value, count) in [
        (8, 1, 1),
        (24, 0x15, 0),
        (32, 0x17, 1),
        (40, 0, 0),
        (4, 0, 1),
    ] {
        let mut m = M::default();
        m.write(16, 0x17).unwrap();
        m.write(4, 1).unwrap();
        assert!(m.write(20, 0x810).unwrap().is_empty());
        assert_eq!(m.write(offset, value).unwrap().len(), count);
        assert!(m.write(8, 0).unwrap().is_empty());
    }
}

#[test]
fn inactive_rbar_moves_do_not_pend() {
    for (ctrl, attr) in [(0, 0x17), (1, 0x16)] {
        let mut m = M::default();
        m.write(16, attr).unwrap();
        m.write(4, ctrl).unwrap();
        m.write(12, 0x800).unwrap();
        assert!(m.write(8, 1).unwrap().is_empty());
    }
}

#[test]
fn repeated_rbar_moves_replace_only_the_pending_region() {
    let mut m = M::default();
    m.write(16, 0x17).unwrap();
    m.write(4, 1).unwrap();
    m.write(28, 0x800).unwrap();
    assert!(m.write(36, 0x400).unwrap().is_empty());
    let reports = m.write(12, 0x11).unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].1, "region 0 base 0x00000400, SIZE 4096 B");
}

#[test]
fn rbar_alignment_pending_until_rasr_or_take() {
    let mut m = M::default();
    region(&mut m, 0, 0, 0x0300000f);
    m.write(4, 1).unwrap();

    m.write(12, 0x20).unwrap();
    assert!(m.alignment_pending());
    m.write(16, 0x0300000f).unwrap();
    assert!(!m.alignment_pending());

    m.write(12, 0x40).unwrap();
    assert!(m.alignment_pending());
    assert!(m.take_pending_alignment().is_some());
    assert!(!m.alignment_pending());
}
