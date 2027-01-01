mod common;
use mimop::{board::MmioPolicy, state::SaveState, time::Tick};
use mimop_stm32l476::memory_map::*;
#[test]
fn live_fetch_and_bitband_share_sram2() {
    let mut s = common::program(&[0xe7fe]);
    for (exec, write) in [
        (SRAM2_BASE, SRAM2_ALIAS_BASE),
        (SRAM2_ALIAS_BASE, SRAM2_BASE),
    ] {
        for val in [1, 2] {
            s.cpu_write32(write, 0xe7fe2000 | val).unwrap();
            s.cpu_mut().set_pc(exec);
            s.run_until(Tick(s.current_tick().0 + 1));
            assert_eq!(s.cpu().r[0], val);
        }
    }
    s.cpu_write32(0x2230_0000, 1).unwrap();
    assert_eq!(s.peek(SRAM2_BASE, 1), Some(3));
    let state = s.save_state().unwrap();
    s.cpu_write32(SRAM2_BASE, 0).unwrap();
    s.restore_state(&state).unwrap();
    assert_eq!(s.cpu_read32(SRAM2_ALIAS_BASE), Ok(0xe7fe2003));
}
#[test]
fn gpio_reset_and_ascr() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x4c, 0xff).unwrap();
    for (base, reset) in [
        (GPIOA_BASE, 0xabff_ffff),
        (GPIOB_BASE, 0xffff_febf),
        (GPIOH_BASE, !0),
    ] {
        assert_eq!(s.cpu_read32(base), Ok(reset));
        s.cpu_write32(base + 44, !0).unwrap();
        assert_eq!(s.cpu_read32(base + 44), Ok(65535));
    }
    s.cpu_write32(RCC_BASE + 0x2c, 1).unwrap();
    s.cpu_write32(RCC_BASE + 0x2c, 0).unwrap();
    assert_eq!(s.cpu_read32(GPIOA_BASE + 44), Ok(0));
}
#[test]
fn named_halts_and_lenient_storage() {
    for (addr, name) in [
        (CAN1_BASE, "peripheral CAN1"),
        (FLASH_INTERFACE_BASE + 0x1c, "register FLASH"),
    ] {
        let mut s = common::program(&[0x6008, 0xe7fe]);
        s.cpu_mut().r[1] = addr;
        s.cpu_mut().r[0] = 42;
        let mut l = s.fork().unwrap();
        s.step_one();
        assert!(
            s.halt_reason()
                .unwrap_or_else(|| panic!("expected halt at {addr:#x}"))
                .contains(&format!("unimplemented STM32L476 {name}"))
        );
        l.set_mmio_policy(MmioPolicy::Lenient);
        assert!(l.step_one());
        assert_eq!(l.cpu_read32(addr), Ok(42));
        assert_eq!(l.lenient_mmio_warnings().len(), 1);
    }
}
const INITIAL_SP: u32 = 0x20020000;
fn elf32(machine: u16, paddr: u32, payload: &[u8], memsz: u32) -> Vec<u8> {
    let mut elf = Vec::new();
    elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0]);
    elf.extend_from_slice(&[0; 8]);
    elf.extend_from_slice(&2u16.to_le_bytes());
    elf.extend_from_slice(&machine.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&52u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&0u32.to_le_bytes());
    elf.extend_from_slice(&52u16.to_le_bytes());
    elf.extend_from_slice(&32u16.to_le_bytes());
    elf.extend_from_slice(&1u16.to_le_bytes());
    elf.extend_from_slice(&40u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&0u16.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&84u32.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&paddr.to_le_bytes());
    elf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    elf.extend_from_slice(&memsz.to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes());
    elf.extend_from_slice(&4u32.to_le_bytes());
    elf.extend_from_slice(payload);
    elf
}

fn vectors() -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&INITIAL_SP.to_le_bytes());
    v.extend_from_slice(&0x0800_0009u32.to_le_bytes());
    v.extend_from_slice(&0x200au16.to_le_bytes());
    v
}

fn elf_with_sram(flash: &[u8], sram: &[u8], sram_memsz: u32) -> Vec<u8> {
    let mut elf = elf32(40, 0x0800_0000, flash, flash.len() as u32);
    let payload = elf.split_off(84);
    elf[44..46].copy_from_slice(&2u16.to_le_bytes());
    elf[56..60].copy_from_slice(&116u32.to_le_bytes());
    elf.extend_from_slice(&1u32.to_le_bytes());
    elf.extend_from_slice(&(116u32 + flash.len() as u32).to_le_bytes());
    elf.extend_from_slice(&0x2000_0000u32.to_le_bytes());
    elf.extend_from_slice(&0x2000_0000u32.to_le_bytes());
    elf.extend_from_slice(&(sram.len() as u32).to_le_bytes());
    elf.extend_from_slice(&sram_memsz.to_le_bytes());
    elf.extend_from_slice(&5u32.to_le_bytes());
    elf.extend_from_slice(&4u32.to_le_bytes());
    elf.extend_from_slice(&payload);
    elf.extend_from_slice(sram);
    elf
}
#[test]
fn elf_physical_sram2_and_zero_tail() {
    let mut elf = elf_with_sram(&vectors(), &[1, 2], 4);
    elf[96..100].copy_from_slice(&SRAM2_BASE.to_le_bytes());
    let mut s = common::program(&[0xe7fe]);
    s.load_elf(&elf).unwrap();
    assert_eq!(s.peek(SRAM2_ALIAS_BASE, 4), Some(513));
}

#[test]
fn cortex_m4f_and_systick_reference() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(0xe000ed00), Ok(0x410fc241));
    assert_eq!(s.cpu_read32(0xe000e004), Ok(2));
    assert_eq!(s.cpu_read32(0xe000e01c), Ok(4999));
    s.cpu_write32(0xe000e108, !0).unwrap();
    assert_eq!(s.cpu_read32(0xe000e108), Ok(0x37fff));
    s.cpu_write32(0xe000e014, 3).unwrap();
    s.cpu_write32(0xe000e010, 1).unwrap();
    s.run_until(Tick(31));
    assert_eq!(s.cpu_read32(0xe000e010).unwrap() & 65536, 0);
    s.run_until(Tick(32));
    assert_eq!(s.cpu_read32(0xe000e010).unwrap() & 65536, 65536);
}

#[test]
fn sram2_extent_and_snapshot() {
    let mut s = common::program(&[0xe7fe]);
    for base in [SRAM2_BASE, SRAM2_ALIAS_BASE] {
        s.cpu_write32(base + SRAM2_SIZE - 4, 0x11223344).unwrap();
        assert!(s.cpu_read32(base + SRAM2_SIZE).is_err());
    }
    let snap = s.snapshot();
    assert_eq!(snap.sram1.len(), 96 * 1024);
    assert_eq!(snap.sram2.len(), 32 * 1024);
    assert_eq!(&snap.sram2[32764..], &0x11223344u32.to_le_bytes());
}
#[test]
fn lenient_resets_warnings_and_bit_band_survive_restore() {
    let mut s = common::program(&[0x6808, 0xe7fe]);
    s.set_mmio_policy(MmioPolicy::Lenient);
    s.cpu_mut().r[1] = FLASH_INTERFACE_BASE + 0x1c;
    assert!(s.step_one());
    assert_eq!(s.cpu().r[0], 0);
    s.cpu_write32(0x4200_0000 + 32 * (CAN1_BASE - 0x4000_0000) + 4, 1)
        .unwrap();
    let mut b = common::program(&[0xe7fe]);
    b.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(b.cpu_read32(CAN1_BASE), Ok(0x10002));
    assert_eq!(b.lenient_mmio_warnings().len(), 1);
    assert_eq!(b.lenient_mmio_warnings(), s.lenient_mmio_warnings());
}

#[test]
fn lenient_load_reads_architectural_mpu_type() {
    let mut s = common::program(&[0x6808]);
    s.cpu_mut().r[1] = 0xe000_ed90;
    s.set_mmio_policy(MmioPolicy::Lenient);
    assert!(s.step_one());
    assert_eq!(s.cpu().r[0], 0x800);
}

#[test]
fn flash_boot_and_non_flash_remap() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.peek(4, 4), s.peek(FLASH_BASE + 4, 4));
    s.cpu_write32(RCC_BASE + 0x60, 1).unwrap();
    s.cpu_write32(SYSCFG_BASE, 3).unwrap();
    assert!(!s.step_one());
    assert!(s.halt_reason().unwrap().contains("MEMRMP"));
}

#[test]
fn dbgmcu_control_and_freeze_masks_survive_restore() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(DBGMCU_BASE, 0).unwrap();
    assert_eq!(s.cpu_read32(DBGMCU_BASE).unwrap() & 0xfff, 0x415);
    // STM32L476.svd DBGMCU_CR, APB1_FZR1/2 and APB2_FZR.
    let masks = [0xe7, 0x82e0_1c3f, 0x20, 0x72800];
    for i in 1..=4 {
        let a = DBGMCU_BASE + 4 * i;
        assert_eq!(s.cpu_read32(a), Ok(0));
        s.cpu_write32(a, !0).unwrap();
    }
    let bytes = s.save_state().unwrap();
    let mut restored = common::program(&[0xe7fe]);
    restored.restore_state(&bytes).unwrap();
    for (i, mask) in masks.into_iter().enumerate() {
        assert_eq!(
            restored.cpu_read32(DBGMCU_BASE + 4 * (i as u32 + 1)),
            Ok(mask)
        );
    }
}

#[test]
fn irq_82_is_reserved() {
    let mut s = common::program(&[0xe7fe]);
    for addr in [0xe000_e108, 0xe000_e208] {
        s.cpu_write32(addr, 1 << 18).unwrap();
        assert_eq!(s.cpu_read32(addr), Ok(0));
    }
}

#[test]
fn debug_revision_four() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(DBGMCU_BASE), Ok(0x1007_6415));
}

#[test]
fn reserved_remap_bit_does_not_request_remap() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x60, 1).unwrap();
    s.cpu_write32(SYSCFG_BASE, 8).unwrap();
    assert_eq!(s.cpu_read32(SYSCFG_BASE), Ok(0));
    assert!(s.step_one());
}

#[test]
fn firewall_disable_can_only_be_cleared() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x60, 1).unwrap();
    for (v, expected) in [(1, 1), (0, 0), (1, 0)] {
        s.cpu_write32(SYSCFG_BASE + 4, v).unwrap();
        assert_eq!(s.cpu_read32(SYSCFG_BASE + 4), Ok(expected));
    }
}

// RM0351 §32.7.18. TIM16_OR2 is decoded in both MMIO policies.
#[test]
fn tim16_break_selection_is_a_hardware_register() {
    for policy in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        let mut s = common::program(&[0xe7fe]);
        s.set_mmio_policy(policy);
        s.cpu_write32(RCC_BASE + 0x60, 1 << 17).unwrap();
        assert_eq!(s.cpu_read32(TIM16_BASE + 0x60), Ok(1));
        s.cpu_write32(TIM16_BASE + 0x60, 42).unwrap();
        assert_eq!(s.cpu_read32(TIM16_BASE + 0x60), Ok(2));
        assert!(s.lenient_mmio_warnings().is_empty());
    }
}
