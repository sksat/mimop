mod common;

use essiun_core::bus::BusError;
use essiun_stm32h743::memory_map as m;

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
fn injection_obeys_h743_extents_and_invalidates_cached_code() {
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
    assert!(s.inject_sram_xor(0x2002_0000, 1).is_err());
    assert!(s.inject_flash_xor(0x0820_0000, 1).is_err());
}

#[test]
fn boot_and_cpu_clock() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(0xe000_ed08), Ok(m::FLASH_BASE));
    assert_eq!(s.peek(0, 4), Some(0));
    assert!(matches!(
        s.cpu_read32(0x22000000),
        Err(BusError::Unmapped { .. })
    ));
    s.cpu_write32(common::R + 24, 8).unwrap();
    assert_eq!(s.sys_clk_hz(), 64_000_000);
    assert_eq!(s.bus().rcc().clocks().hclk_hz, 32_000_000);
    s.cpu_write32(0xe000_ed08, 0).unwrap();
    s.reset().unwrap();
    assert_eq!(s.scs().vtor(), m::FLASH_BASE);
}
