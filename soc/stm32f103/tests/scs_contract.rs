mod common;

#[test]
fn m3_registers() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(0xe000_ed00), Ok(0x411f_c231));
    for (addr, mask) in [
        (0xe000_ed14, 0x21b),
        (0xe000_ed08, 0x3fff_fe00),
        (0xe000_e008, 7),
        (0xe000_ed10, 0x16),
    ] {
        assert_eq!(s.cpu_read32(addr), Ok(0));
        s.cpu_write32(addr, if addr == 0xe000_ed14 { !(1 << 8) } else { !0 })
            .unwrap();
        assert_eq!(s.cpu_read32(addr), Ok(mask));
        s.cpu_write32(addr, 0).unwrap();
    }
    for offset in [0xd88, 0xf34, 0xf38, 0xf3c, 0xf40, 0xf44, 0xf48] {
        s.cpu_write32(0xe000_e000 + offset, !0).unwrap();
        assert_eq!(s.cpu_read32(0xe000_e000 + offset), Ok(0));
    }
    assert!(s.step_one());
}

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
fn bfhfnmign_halts() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(0xe000_ed14, 1 << 8).unwrap();
    assert!(!s.step_one());
    assert_eq!(
        s.halt_reason(),
        Some("unsupported: CCR.BFHFNMIGN=1 at PC 0x08000100")
    );
}

#[test]
fn absent_mpu_is_raz_wi() {
    let mut s = common::program(&[0xe7fe]);
    for addr in (0xe000_ed90..=0xe000_edb8).step_by(4) {
        assert_eq!(s.cpu_read32(addr), Ok(0));
        s.cpu_write32(addr, !0).unwrap();
        assert_eq!(s.cpu_read32(addr), Ok(0));
    }
    assert!(s.step_one());
}
