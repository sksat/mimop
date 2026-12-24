use essiun_core::state::SaveState;
use essiun_stm32h743::{elf::ElfError, memory_map::*, system::Stm32h743System};
fn image(base: u32) -> Vec<u8> {
    let mut elf = vec![0; 116];
    elf[..7].copy_from_slice(b"\x7fELF\x01\x01\x01");
    for (offset, value) in [(16, 2u16), (18, 40), (40, 52), (42, 32), (44, 2), (46, 40)] {
        elf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    for (offset, value) in [
        (20, 1),
        (24, base | 1),
        (28, 52),
        (52, 1),
        (56, 116),
        (60, FLASH_BASE),
        (64, FLASH_BASE),
        (68, 8),
        (72, 8),
        (84, 1),
        (88, 124),
        (92, base),
        (96, base),
        (100, 2),
        (104, 8),
    ] {
        elf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    elf.extend(0x20020000u32.to_le_bytes());
    elf.extend((base | 1).to_le_bytes());
    elf.extend(0x2005u16.to_le_bytes());
    elf
}
#[test]
fn loading_is_a_power_on_for_every_ram() {
    const LAST_WORDS: [u32; 8] = [
        ITCM_BASE + 0xfffc,
        DTCM_BASE + 0x1_fffc,
        AXI_SRAM_BASE + 0x7_fffc,
        SRAM1_BASE + 0x1_fffc,
        SRAM2_BASE + 0x1_fffc,
        SRAM3_BASE + 0x7ffc,
        SRAM4_BASE + 0xfffc,
        BACKUP_SRAM_BASE + 0xffc,
    ];
    let mut s = Stm32h743System::new(None);
    for addr in LAST_WORDS {
        s.cpu_write32(addr, 0x1234_5678).unwrap();
    }
    s.load_elf(&image(ITCM_BASE)).unwrap();
    for addr in LAST_WORDS {
        assert_eq!(s.cpu_read32(addr), Ok(0), "{addr:#010x}");
    }
}

#[test]
fn boot_and_execute_ram_segments() {
    let mut s = Stm32h743System::new(None);
    for base in [
        ITCM_BASE,
        DTCM_BASE,
        AXI_SRAM_BASE,
        SRAM1_BASE,
        SRAM2_BASE,
        SRAM3_BASE,
        SRAM4_BASE,
        BACKUP_SRAM_BASE,
    ] {
        let result = s.load_elf(&image(base)).unwrap();
        assert_eq!(result.segments_loaded, 2);
        assert_eq!(s.scs().vtor(), FLASH_BASE);
        assert_eq!(s.cpu().pc(), base);
        assert_eq!(s.cpu().sp_main(), 0x20020000);
        assert_eq!(s.peek(base + 4, 4), Some(0));
        assert!(s.step_one());
        assert_eq!(s.cpu().r[0], 5);
    }
    for base in [0xfffc, 0x2001fffc, 0x24080000, 0x40000000] {
        assert!(matches!(
            s.load_elf(&image(base)),
            Err(ElfError::Segment(_))
        ));
    }
}

#[test]
fn missing_vectors_do_not_boot_erased_flash() {
    let mut s = Stm32h743System::new(None);
    s.load_elf(&image(AXI_SRAM_BASE)).unwrap();
    let mut ram_only = image(ITCM_BASE);
    ram_only[52..56].copy_from_slice(&0u32.to_le_bytes());
    assert!(matches!(s.load_elf(&ram_only), Err(ElfError::Reset(_))));
    assert_eq!(s.cpu().pc(), AXI_SRAM_BASE);
}

#[test]
fn one_load_segment_spans_all_d2_banks() {
    let mut s = Stm32h743System::new(None);
    let mut elf = image(SRAM1_BASE);
    let size = 288u32 * 1024;
    elf[100..104].copy_from_slice(&(size - 4).to_le_bytes());
    elf[104..108].copy_from_slice(&size.to_le_bytes());
    elf.resize(124 + size as usize - 4, 0xab);
    elf[124 + (SRAM2_BASE - SRAM1_BASE) as usize] = 0xcd;
    assert_eq!(s.load_elf(&elf).unwrap().segments_loaded, 2);
    let saved = s.save_state().unwrap();
    let mut restored = Stm32h743System::new(None);
    restored.restore_state(&saved).unwrap();
    for s in [&s, &restored] {
        assert_eq!(s.peek(SRAM1_BASE, 2), Some(0x2005));
        assert_eq!(s.peek(SRAM2_BASE, 4), Some(0xabababcd));
        assert_eq!(s.peek(SRAM3_BASE + 0x7ff8, 4), Some(0xabababab));
        assert_eq!(s.peek(SRAM3_BASE + 0x7ffc, 4), Some(0));
    }
}

#[test]
fn package_survives_load_and_restore() {
    use essiun_stm32h743::{Config, Package, Part};
    let mut s = Stm32h743System::with_config(Config {
        part: Part::H753,
        package: Package::Tfbga240,
        hse_hz: None,
        hse_bypass: false,
        lse_hz: None,
    });
    s.load_elf(&image(ITCM_BASE)).unwrap();
    assert_eq!(s.bus().package(), Package::Tfbga240);
    let mut restored = Stm32h743System::with_part(Part::H753, None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(restored.bus().package(), Package::Tfbga240);
}
