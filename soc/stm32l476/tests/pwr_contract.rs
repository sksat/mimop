mod common;
use essiun_core::time::Tick;
use essiun_stm32l476::memory_map::*;
#[test]
fn vos_and_low_power_settle() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
    assert_eq!(s.cpu_read32(PWR_BASE), Ok(0x200));
    s.cpu_write32(RCC_BASE, 0x59).unwrap();
    s.cpu_write32(PWR_BASE, 0x4402).unwrap();
    assert_ne!(s.cpu_read32(PWR_BASE + 20).unwrap() & 1024, 0);
    s.run_until(Tick(50));
    assert_eq!(s.cpu_read32(PWR_BASE + 20), Ok(512));
    s.cpu_write32(RCC_BASE, 0x69).unwrap();
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("LPR"));
}
#[test]
fn latency_checked_at_effective_transition() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(FLASH_INTERFACE_BASE), Ok(0x600));
    s.cpu_write32(RCC_BASE + 8, 8 << 4).unwrap();
    s.cpu_write32(RCC_BASE, 0xa9).unwrap();
    assert!(s.step_one());
    s.cpu_write32(RCC_BASE + 8, 0).unwrap();
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("LATENCY"));
}

#[test]
fn flash_table_and_vos_are_independent() {
    for (vos, range, min_latency) in [
        (1, 8, 0),
        (1, 9, 1),
        (1, 10, 1),
        (1, 11, 2),
        (2, 7, 1),
        (2, 8, 2),
        (2, 9, 3),
    ] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
        s.cpu_write32(PWR_BASE, vos << 9).unwrap();
        s.cpu_write32(FLASH_INTERFACE_BASE, min_latency).unwrap();
        s.cpu_write32(RCC_BASE, range << 4 | 9).unwrap();
        assert!(s.step_one());
        if min_latency > 0 {
            s.cpu_write32(FLASH_INTERFACE_BASE, min_latency - 1)
                .unwrap();
            assert!(!s.step_one());
            assert!(s.halt_reason().unwrap().contains("LATENCY"));
        }
    }
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
    s.cpu_write32(FLASH_INTERFACE_BASE, 4).unwrap();
    s.cpu_write32(RCC_BASE, 0xa9).unwrap();
    s.cpu_write32(PWR_BASE, 0x400).unwrap();
    assert!(!s.step_one());
    assert!(s.halt_reason().unwrap().contains("VOS"));
}

#[test]
fn reserved_flash_latency_halts() {
    for latency in 5..=7 {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(FLASH_INTERFACE_BASE, latency).unwrap();
        assert!(!s.step_one());
        assert!(
            s.halt_reason()
                .unwrap()
                .contains("reserved FLASH ACR LATENCY")
        );
    }
}
