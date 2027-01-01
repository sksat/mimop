mod common;
use common::*;
use mimop::state::SaveState;
use mimop_stm32h743::memory_map::*;

/// The first and last word of every RAM bank (RM0433 §2.3).
const RAM_WORDS: [(u32, u32); 8] = [
    (ITCM_BASE, 64 * 1024),
    (DTCM_BASE, 128 * 1024),
    (AXI_SRAM_BASE, 512 * 1024),
    (SRAM1_BASE, 128 * 1024),
    (SRAM2_BASE, 128 * 1024),
    (SRAM3_BASE, 32 * 1024),
    (SRAM4_BASE, 64 * 1024),
    (BACKUP_SRAM_BASE, 4096),
];

#[test]
fn ram_survives_software_and_pin_reset() {
    let mut s = program(&[0xe7fe]);
    let words = RAM_WORDS
        .map(|(base, size)| [base, base + size - 4])
        .concat();
    for (round, software) in [true, false].into_iter().enumerate() {
        for &addr in &words {
            s.cpu_write32(addr, addr ^ (0x1234_5678 + round as u32))
                .unwrap();
        }
        if software {
            s.cpu_write32(0xe000_ed0c, 0x05fa_0004).unwrap();
            assert!(s.step_one());
        } else {
            s.reset().unwrap();
        }
        for &addr in &words {
            assert_eq!(
                s.cpu_read32(addr),
                Ok(addr ^ (0x1234_5678 + round as u32)),
                "{addr:#010x} software={software}"
            );
        }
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

#[test]
fn rtc_backup_domain() {
    let mut s = program(&[0xe7fe]);
    let gate = R + 0xf4;
    let bkp = 0x5800_4050;
    s.cpu_write32(gate, 1 << 16).unwrap();
    s.cpu_write32(bkp, 9).unwrap();
    assert_eq!(s.cpu_read32(bkp), Ok(0));
    s.cpu_write32(P, 256).unwrap();
    for i in 0..32 {
        s.cpu_write32(bkp + i * 4, !i).unwrap();
    }
    s.reset().unwrap();
    assert_eq!(s.cpu_read32(bkp), Ok(0));
    s.cpu_write32(gate, 1 << 16).unwrap();
    s.cpu_write32(R + 0x70, 1 << 16).unwrap();
    let saved = s.save_state().unwrap();
    s.cpu_write32(P, 256).unwrap();
    s.cpu_write32(R + 0x70, 1 << 16).unwrap();
    s.cpu_write32(bkp, 42).unwrap();
    s.cpu_write32(R + 0x70, 0).unwrap();
    for i in 0..32 {
        assert_eq!(s.cpu_read32(bkp + i * 4), Ok(0));
    }
    s.restore_state(&saved).unwrap();
    for i in 0..32 {
        assert_eq!(s.cpu_read32(bkp + i * 4), Ok(!i));
    }
}

#[test]
fn rtc_word_access() {
    let mut b = bus();
    w(&mut b, R + 0xf4, 1 << 16);
    // RM0433 §§16.4.6, 46.3.8, 46.6. The APB4 bridge presents
    // a word to BKP0R even for a narrow request.
    w(&mut b, P, 1 << 8);
    b.write8(&(), 0x58004051, 0x57).unwrap();
    assert_eq!(b.read32(&(), 0x58004050), Ok(0x5757_5757));
    b.write16(&(), 0x58004052, 0x1234).unwrap();
    assert_eq!(b.read16(&(), 0x58004050), Ok(0x1234));
    assert_eq!(b.read8(&(), 0x58004053), Ok(0x12));
    assert!(b.write32(&(), 0x58004018, 0xca).is_err());
    assert!(b.read32(&(), 0x580040d0).is_err());
}

#[test]
fn rtc_domain_reset_scope() {
    let mut s = program(&[0xe7fe]);
    let rtc = 0x58004000;
    for (a, v) in [
        (P, 256),
        (R + 0xf4, 65536),
        (rtc + 36, 202),
        (rtc + 36, 83),
        (rtc + 8, 1 << 18),
        (rtc + 80, 99),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.cpu_write32(0xe000_ed0c, 0x05fa_0004).unwrap();
    assert!(s.step_one());
    s.cpu_write32(R + 0xf4, 65536).unwrap();
    assert_eq!(s.cpu_read32(rtc + 8), Ok(1 << 18));
    assert_eq!(s.cpu_read32(rtc + 80), Ok(99));
    s.cpu_write32(P, 256).unwrap();
    s.cpu_write32(R + 0x70, 65536).unwrap();
    s.cpu_write32(R + 0x70, 0).unwrap();
    assert_eq!(s.cpu_read32(rtc + 8), Ok(0));
    assert_eq!(s.cpu_read32(rtc + 80), Ok(0));
}
