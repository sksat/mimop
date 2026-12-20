mod common;
use essiun_core::time::Tick;
use essiun_stm32l476::memory_map::*;
#[test]
fn vos_and_low_power_settle() {
    let mut s = common::program(&[0xe7fe]);
    s.set_op_limit_policy(essiun_core::board::OpLimitPolicy::Strict);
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
    s.set_op_limit_policy(essiun_core::board::OpLimitPolicy::Strict);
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
        s.set_op_limit_policy(essiun_core::board::OpLimitPolicy::Strict);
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
    s.set_op_limit_policy(essiun_core::board::OpLimitPolicy::Strict);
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

#[test]
fn warn_records_every_violated_limit_and_still_halts_on_reserved_encodings() {
    use essiun_core::board::OpLimitPolicy;
    // VOS range 2 caps SYSCLK at 26 MHz; MSI range 11 is 48 MHz, and
    // LATENCY 0 is below the range-2 table for 48 MHz as well.
    let mut s = common::program(&[0xe7fe]);
    s.set_op_limit_policy(OpLimitPolicy::Warn);
    s.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
    s.cpu_write32(PWR_BASE, 0x400).unwrap();
    s.cpu_write32(FLASH_INTERFACE_BASE, 0).unwrap();
    s.cpu_write32(RCC_BASE, 0xb9).unwrap();
    assert!(s.step_one(), "{:?}", s.halt_reason());
    assert!(s.step_one());
    let warnings = s.op_limit_warnings();
    for kind in [
        "STM32L476 SYSCLK exceeds VOS range limit",
        "STM32L476 FLASH ACR LATENCY insufficient for HCLK and VOS",
    ] {
        assert_eq!(
            warnings.iter().filter(|w| w.contains(kind)).count(),
            1,
            "{warnings:?}"
        );
    }
    s.cpu_write32(FLASH_INTERFACE_BASE, 6).unwrap();
    assert!(!s.step_one());
    assert!(
        s.halt_reason()
            .unwrap()
            .contains("reserved FLASH ACR LATENCY")
    );

    s.load_elf(&minimal_elf()).unwrap();
    assert!(s.op_limit_warnings().is_empty());
    assert_eq!(s.op_limit_policy(), OpLimitPolicy::Warn);
}

/// One PT_LOAD at the flash base holding SP, a reset vector and `b .`.
fn minimal_elf() -> Vec<u8> {
    let image: Vec<u8> = [0x2002_0000u32, 0x0800_0009]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .chain([0xfe, 0xe7, 0, 0])
        .collect();
    let mut elf = vec![0x7f, b'E', b'L', b'F', 1, 1, 1];
    elf.resize(16, 0);
    for half in [2u16, 40] {
        elf.extend_from_slice(&half.to_le_bytes());
    }
    for word in [1u32, 0x0800_0009, 52, 0, 0x0500_0000] {
        elf.extend_from_slice(&word.to_le_bytes());
    }
    for half in [52u16, 32, 1, 40, 0, 0] {
        elf.extend_from_slice(&half.to_le_bytes());
    }
    let size = image.len() as u32;
    for word in [1u32, 84, 0x0800_0000, 0x0800_0000, size, size, 5, 4] {
        elf.extend_from_slice(&word.to_le_bytes());
    }
    elf.extend_from_slice(&image);
    elf
}
