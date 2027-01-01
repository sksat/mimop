use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f4::{
    bus::Stm32f411Bus,
    memory_map::{FLASH_BASE as B, FLASH_INTERFACE_BASE as F},
};

#[test]
fn word_program_sector_and_mass_erase() {
    let mut b = Stm32f411Bus::new(None);
    for k in [0x45670123, 0xcdef89ab] {
        b.write32(&(), F + 4, k).unwrap();
    }
    b.write32(&(), F + 16, 0x201).unwrap();
    b.write16(&(), B, 0).unwrap();
    assert_eq!(b.read32(&(), F + 12), Ok(64));
    b.write32(&(), F + 12, 64).unwrap();
    b.write32(&(), B, 0x1234).unwrap();
    assert_eq!(b.read32(&(), F + 12), Ok(1 << 16));
    b.set_now(Tick(10000));
    assert_eq!(b.read32(&(), 0), Ok(0x1234));
    b.load_flash(16384, &[0]);
    b.write32(&(), F + 16, 0x10002).unwrap();
    b.set_now(Tick(20_000_000));
    assert_eq!(b.read32(&(), B), Ok(!0));
    assert_eq!(b.read8(&(), B + 16384), Ok(0));
    b.write32(&(), F + 16, 0x10004).unwrap();
    b.set_now(Tick(200_000_000));
    assert_eq!(b.read8(&(), B + 16384), Ok(255));
}
#[path = "common/program.rs"]
mod common;
#[test]
fn busy_fetch_split_and_restore() {
    use mimop::state::SaveState;
    let mut s = common::program(&[0xe7fe]);
    for k in [0x45670123, 0xcdef89ab] {
        s.cpu_write32(F + 4, k).unwrap();
    }
    s.cpu_write32(F + 16, 0x201).unwrap();
    s.cpu_write32(B + 64, 0).unwrap();
    s.run_until(Tick(50));
    assert_eq!(s.executed_instructions(), 0);
    let bytes = s.save_state().unwrap();
    let mut t = common::program(&[0xe7fe]);
    t.restore_state(&bytes).unwrap();
    for _ in 50..300 {
        t.step_one();
    }
    s.run_until(Tick(300));
    assert_eq!(s.executed_instructions(), 44);
    assert_eq!(s.save_state().unwrap(), t.save_state().unwrap());
}

#[test]
fn sram_code_retries_a_busy_data_load_at_completion() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(0x20000000, 0x68082007).unwrap(); // movs r0,#7; ldr r0,[r1]
    s.cpu_write32(0x20000004, 0xe7fee7fe).unwrap();
    s.cpu_mut().set_pc(0x20000000);
    s.cpu_mut().r[1] = 64;
    for k in [0x45670123, 0xcdef89ab] {
        s.cpu_write32(F + 4, k).unwrap();
    }
    s.cpu_write32(F + 16, 0x201).unwrap();
    s.cpu_write32(B + 64, 42).unwrap();
    s.run_until(Tick(100));
    assert_eq!(s.cpu().r[0], 7);
    assert_eq!(s.executed_instructions(), 1);
    s.run_until(Tick(257));
    assert_eq!(s.cpu().r[0], 42);
}

#[test]
fn sram_status_poll_with_inactive_watchdog_matches_steps() {
    use mimop::state::SaveState;
    let mut s = common::program(&[0xe7fe]);
    // Reload key, read SR, shift BSY into N, branch back if still busy.
    s.cpu_write32(0x20000000, 0x68cd6010).unwrap();
    s.cpu_write32(0x20000004, 0xd4fb03ed).unwrap();
    s.cpu_mut().set_pc(0x20000000);
    s.cpu_mut().r[0] = 0xaaaa;
    s.cpu_mut().r[1] = F;
    s.cpu_mut().r[2] = 0x40003000;
    for k in [0x45670123, 0xcdef89ab] {
        s.cpu_write32(F + 4, k).unwrap();
    }
    s.cpu_write32(F + 16, 0x1000a).unwrap();
    let mut t = s.fork().unwrap();
    for _ in 0..1000 {
        assert!(t.step_one());
    }
    s.run_until(Tick(1000));
    assert!(s.poll_ff_ticks() > 900);
    assert!(s.save_state().unwrap() == t.save_state().unwrap());
}

#[test]
// RM0383 §§3.6.2–5, RM0390 §3.6.
fn options_protect_sectors_and_level_two_survives_restore() {
    use mimop::state::SaveState;
    let mut s = common::program(&[0xe7fe]);
    for k in [0x08192a3b, 0x4c5d6e7f] {
        s.cpu_write32(F + 8, k).unwrap();
    }
    s.cpu_write32(F + 20, 0x0ffe_ccee).unwrap();
    assert_eq!(s.cpu_read32(F + 12), Ok(65536));
    s.run_until(Tick(37));
    let saved = s.save_state().unwrap();
    let mut t = common::program(&[0xe7fe]);
    t.restore_state(&saved).unwrap();
    let mut seed = 37u32;
    for _ in 0..8 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(t.current_tick().0 + u64::from(seed % 91 + 1));
        while t.current_tick() < end {
            assert!(t.step_one());
        }
        s.run_until(end);
        assert!(s.save_state().unwrap() == t.save_state().unwrap());
    }
    s.run_until(Tick(1000));
    s.reset().unwrap();
    t.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(!mimop_stm32_common::bmp::Machine::memory_accessible(&t, 0));
    for k in [0x08192a3b, 0x4c5d6e7f] {
        t.cpu_write32(F + 8, k).unwrap();
    }
    t.cpu_write32(F + 20, 0x0fff_aaee).unwrap();
    assert_eq!(t.cpu_read32(F + 20).unwrap() & 0xffff00, 0xfecc00);
    for k in [0x45670123, 0xcdef89ab] {
        t.cpu_write32(F + 4, k).unwrap();
    }
    t.cpu_write32(F + 16, 0x10004).unwrap();
    assert_eq!(t.cpu_read32(F + 12).unwrap() & 16, 16);
}

// DS10314 table 45 and DS10693 table 48, typical sector times without VPP.
#[test]
fn psize_selects_the_sector_erase_duration() {
    for (psize, ms) in [(0, 400), (1, 300), (2, 250)] {
        let mut b = Stm32f411Bus::new(None);
        for k in [0x45670123, 0xcdef89ab] {
            b.write32(&(), F + 4, k).unwrap();
        }
        b.write32(&(), F + 16, 0x10002 | (psize << 8)).unwrap();
        b.write32(&(), B, 0).unwrap();
        b.set_now(Tick(16000 * ms - 1));
        assert_eq!(b.read32(&(), F + 12), Ok(65536 | 128));
        b.set_now(Tick(16000 * ms));
        assert_eq!(b.read32(&(), F + 12), Ok(128));
    }
}

// RM0383 §3.6.3. Level 1 regression erases user flash, even under nWRP.
#[test]
fn readout_regression_erases_protected_sectors() {
    let mut b = Stm32f411Bus::new(None);
    b.load_flash(0, &[0; 4]);
    for k in [0x08192a3b, 0x4c5d6e7f] {
        b.write32(&(), F + 8, k).unwrap();
    }
    b.write32(&(), F + 20, 0x0ffe55ee).unwrap();
    b.set_now(Tick(1_000_000));
    assert_eq!(b.read32(&(), B), Ok(0));
    b.write32(&(), F + 20, 0x0fffaaee).unwrap();
    b.set_now(Tick(140_000_000));
    assert_eq!(b.read32(&(), B), Ok(!0));
}

// RM0383 §§3.6.3–5. I-code and D-code have distinct access rights.
#[test]
fn pcrop_code_executes_but_data_and_debug_cannot_read_it() {
    use mimop::debug::DebugTarget;
    let mut s = common::program(&[0x2007, 0xe7fe]);
    for k in [0x08192a3b, 0x4c5d6e7f] {
        s.cpu_write32(F + 8, k).unwrap();
    }
    s.cpu_write32(F + 20, 0x8f01aaee).unwrap();
    s.run_until(Tick(1000));
    s.reset().unwrap();
    s.run_until(Tick(1010));
    assert_eq!(s.cpu().r[0], 7);
    assert_eq!(s.cpu_read32(B + 8), Ok(0));
    assert_ne!(s.cpu_read32(F + 12).unwrap() & 256, 0);
    assert_eq!(s.read_memory(B + 8, &mut [0; 4]), 0);
    assert_eq!(s.write_memory(8, &[0]), 0);
    assert_eq!(s.read_memory(B + 16384, &mut [0; 4]), 4);
}
