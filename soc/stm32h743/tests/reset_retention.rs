mod common;
use common::*;
use essiun_core::state::SaveState;
use essiun_stm32h743::memory_map::{AXI_SRAM_BASE, BACKUP_SRAM_BASE, DTCM_BASE};

#[test]
fn backup_domain_survives_software_and_pin_reset() {
    let mut s = program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(BACKUP_SRAM_BASE), Ok(0));
    for software in [true, false] {
        for addr in [AXI_SRAM_BASE, DTCM_BASE, BACKUP_SRAM_BASE] {
            s.cpu_write32(addr, 0x12345678).unwrap();
        }
        if software {
            s.cpu_write32(0xe000_ed0c, 0x05fa_0004).unwrap();
            assert!(s.step_one());
        } else {
            s.reset().unwrap();
        }
        assert_eq!(s.cpu_read32(AXI_SRAM_BASE), Ok(0));
        assert_eq!(s.cpu_read32(DTCM_BASE), Ok(0));
        assert_eq!(s.cpu_read32(BACKUP_SRAM_BASE), Ok(0x12345678));
    }
}

#[test]
fn backup_sram_round_trips_through_snapshot() {
    let mut s = program(&[0xe7fe]);
    let last = BACKUP_SRAM_BASE + 4092;
    s.cpu_write32(last, 0xabcdef01).unwrap();
    let saved = s.save_state().unwrap();
    s.cpu_write32(last, 0).unwrap();
    s.restore_state(&saved).unwrap();
    assert_eq!(s.cpu_read32(last), Ok(0xabcdef01));
}

#[test]
fn supply_latch_survives_system_resets_and_restore() {
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(P + 12, 0x302).unwrap();
    for software in [true, false] {
        s.cpu_write32(P + 24, 0xc000).unwrap();
        if software {
            s.cpu_write32(0xe000_ed0c, 0x05fa_0004).unwrap();
            assert!(s.step_one());
        } else {
            s.reset().unwrap();
        }
        assert_eq!(s.cpu_read32(P + 12), Ok(0x342));
        assert_eq!(s.cpu_read32(P + 24), Ok(0x4000));
        let saved = s.save_state().unwrap();
        s.restore_state(&saved).unwrap();
        s.cpu_write32(P + 12, 0x301).unwrap();
        assert_eq!(s.cpu_read32(P + 12), Ok(0x342));
        assert_eq!(s.cpu_read32(P + 4), Ok(0x6000));
    }
}
