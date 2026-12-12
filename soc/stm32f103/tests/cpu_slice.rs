mod common;

use essiun_core::bus::BusError;
use essiun_stm32f103::{memory_map as m, system::Stm32f103System};

#[test]
fn sram_and_peripheral_bitband() {
    let mut sys = Stm32f103System::new(None);
    sys.cpu_write32(0x2200_000c, 1).unwrap();
    assert_eq!(sys.peek(m::SRAM_BASE, 4), Some(8));
    assert_eq!(sys.cpu_read32(0x2200_000c).unwrap(), 1);
    sys.cpu_write32(0x2200_000c, 2).unwrap();
    assert_eq!(sys.peek(m::SRAM_BASE, 4), Some(0));
    assert!(matches!(
        sys.cpu_read32(0x220a_0000),
        Err(BusError::Unmapped { .. })
    ));
    sys.cpu_write32(m::RCC_BASE + 0x18, 4).unwrap();
    let odr_bit5 = 0x4200_0000 + ((m::GPIOA_BASE + 0x0c - 0x4000_0000) * 32) + 5 * 4;
    sys.cpu_write32(odr_bit5, 1).unwrap();
    assert_eq!(sys.cpu_read32(m::GPIOA_BASE + 0x0c).unwrap() & 0x20, 0x20);
}

#[test]
fn reset_and_divide() {
    let mut s = common::program(&[0x2109, 0x4249, 0x2202, 0xfb91, 0xf0f2, 0xfbb1, 0xf3f2]);
    assert_eq!(s.cpu().sp_main(), 0x2000_5000);
    assert_eq!(s.cpu().pc(), m::FLASH_BASE + 0x100);
    s.run_until(essiun_core::time::Tick(5));
    assert_eq!((s.cpu().r[0], s.cpu().r[3]), ((-4i32) as u32, 0x7fff_fffb));
    assert_eq!(s.executed_instructions(), 5);
}

#[test]
fn sadd16_and_vmrs_raise_distinct_usage_faults() {
    for (words, bit) in [([0xfa91, 0xf002], 16), ([0xeef1, 0x0a10], 19)] {
        for fused in [false, true] {
            let mut s = common::program(&words);
            s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
            s.cpu_write32(0xe000_ed88, 0x00f0_0000).unwrap();
            assert_eq!(s.cpu_read32(0xe000_ed88), Ok(0));
            if fused {
                s.run_until(essiun_core::time::Tick(1));
            } else {
                assert!(s.step_one());
            }
            assert_eq!(s.cpu().exception_number, 6);
            assert_eq!(s.snapshot().scs.cfsr, 1 << bit);
        }
    }
}

#[test]
fn injection_obeys_c8_extents_and_invalidates_cached_code() {
    let mut s = common::program(&[0x2001, 0xe7fd]);
    s.run_until(essiun_core::time::Tick(20));
    assert_eq!(s.cpu().r[0], 1);
    s.inject_flash_xor((m::FLASH_BASE + 0x100).into(), 3)
        .unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().r[0], 2);
    s.inject_reg_xor(0, "r0", 4).unwrap();
    assert_eq!(s.cpu().r[0], 6);
    s.inject_sram_xor(0x2000_4fff, 128).unwrap();
    assert_eq!(s.peek(0x2000_4fff, 1), Some(128));
    assert!(s.inject_sram_xor(0x2000_5000, 1).is_err());
    assert!(s.inject_flash_xor(0x0801_0000, 1).is_err());
}
