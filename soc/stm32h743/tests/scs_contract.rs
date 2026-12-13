mod common;
#[test]
fn aircr_key_and_reset() {
    let mut s = common::program(&[0x2001, 0xe7fe]);
    s.cpu_write32(0xe000_ed0c, 0x704).unwrap();
    assert_eq!(s.cpu_read32(0xe000_ed0c), Ok(0xfa05_0000));
    s.cpu_write32(0xe000_ed0c, 0x05fa_0300).unwrap();
    assert_eq!(s.cpu_read32(0xe000_ed0c), Ok(0xfa05_0300));
    s.cpu_write32(0xe000_ed0c, 0x05fa_0004).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0100);
    assert_eq!(s.cpu().r[0], 0);
}

#[test]
fn m7_ids() {
    let mut s = common::program(&[0xe7fe]);
    for (offset, id) in [
        (0, 0x411fc271),
        (0x78, 0x09000003),
        (0x7c, 0x8303c003),
        (0x240, 0x1011_0221),
        (0x244, 0x1200_0011),
        (0x248, 0x0000_0040),
    ] {
        assert_eq!(s.cpu_read32(0xe000ed00 + offset), Ok(id));
    }
    for (selector, ccsidr) in [(0, 0xf00f_e019), (1, 0xf01f_e009), (2, 0)] {
        s.cpu_write32(0xe000ed84, selector).unwrap();
        assert_eq!(s.cpu_read32(0xe000ed80), Ok(ccsidr));
    }
}
#[test]
fn unsupported_operations_stop_before_next_instruction() {
    for (op, addr, name) in [
        (0x6808, 0xe000ed90, "MPU"),
        (0x6008, 0xe000ed94, "MPU"),
        (0x6008, 0xe000ef90, "ITCMCR.EN=0"),
        (0x6008, common::F + 4, "FLASH_KEYR"),
    ] {
        for lenient in [false, true] {
            let mut s = common::program(&[op, 0x2242]);
            if lenient {
                s.set_mmio_policy(essiun_core::board::MmioPolicy::Lenient);
            }
            s.cpu_mut().r[1] = addr;
            s.run_until(essiun_core::time::Tick(2));
            assert!(
                s.halt_reason().is_some_and(|r| r.contains(name)),
                "{:?}",
                s.halt_reason()
            );
            assert_eq!(s.executed_instructions(), 1);
            assert!(
                s.halt_reason().unwrap().contains("0x08000100"),
                "{:?}",
                s.halt_reason()
            );
        }
    }
}
#[test]
fn cmsis_cache_enable() {
    // CCSIDR supplies both loop bounds. Count every DCISW to detect a truncated sweep.
    let mut s = common::program(&[
        0xf3bf, 0x8f4f, 0xf3bf, 0x8f6f, 0x650b, 0xf3bf, 0x8f4f, 0xf3bf, 0x8f6f, 0x6942, 0xf442,
        0x3200, 0x6142, 0xf3bf, 0x8f4f, 0xf3bf, 0x8f6f, 0xf8c0, 0x3084, 0xf3bf, 0x8f4f, 0xf8d0,
        0x2080, 0xf3c2, 0x344e, 0xf3c2, 0x05c9, 0x0166, 0xea46, 0x7685, 0x660e, 0x3701, 0x3d01,
        0xd5f8, 0x3c01, 0xd5f4, 0xf3bf, 0x8f4f, 0x6942, 0xf442, 0x3280, 0x6142, 0xf3bf, 0x8f4f,
        0xf3bf, 0x8f6f, 0x232a, 0xe7fe,
    ]);
    s.cpu_mut().r[..2].copy_from_slice(&[0xe000ed00, 0xe000ef00]);
    s.run_until(essiun_core::time::Tick(4000));
    assert!(!s.is_halted(), "{:?}", s.halt_reason());
    assert_eq!(s.cpu().r[7], 128 * 4);
    assert_eq!(s.cpu().r[3], 42);
    assert_eq!(s.cpu_read32(0xe000ed14), Ok(0x70200));
}

#[test]
fn feature_registers_are_read_only() {
    let mut s = common::program(&[0xe7fe]);
    for (i, expected) in [
        0x30, 0x200, 0x00100000, 0, 0x00100030, 0, 0x01000000, 0, 0x01101110, 0x02112000,
        0x20232231, 0x01111131, 0x01310132,
    ]
    .into_iter()
    .enumerate()
    {
        let addr = 0xe000_ed40 + i as u32 * 4;
        assert_eq!(s.cpu_read32(addr), Ok(expected));
        s.cpu_write32(addr, !expected).unwrap();
        assert_eq!(s.cpu_read32(addr), Ok(expected));
    }
}

#[test]
fn m7_vtor_retains_tbloff() {
    let mut m7 = common::program(&[0xe7fe]);
    for value in [0x2400_0080, u32::MAX] {
        m7.cpu_write32(0xe000_ed08, value).unwrap();
        assert_eq!(m7.cpu_read32(0xe000_ed08), Ok(value & 0xffff_ff80));
    }
}

#[test]
fn invalid_set_way_halts() {
    for offset in [0xf60, 0xf6c, 0xf74] {
        for value in [2, 1, 16, 1 << 12, 1 << 29] {
            let mut s = common::program(&[0x6008, 0xe7fe]);
            s.cpu_mut().r[..2].copy_from_slice(&[value, 0xe000_e000 + offset]);
            s.run_until(essiun_core::time::Tick(2));
            assert!(s.halt_reason().is_some_and(|r| r.contains("set/way")));
        }
    }
}
