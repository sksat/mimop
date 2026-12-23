mod common;
use common::*;
use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32h743::system::Stm32h743System as System;
const CTRL: u32 = 0xe000ed94;
const CFSR: u32 = 0xe000ed28;
const RAM: u32 = 0x24000000;
fn region(s: &mut System, i: u32, base: u32, attr: u32) {
    s.cpu_write32(CTRL + 8, base | 16 | i).unwrap();
    s.cpu_write32(CTRL + 12, attr).unwrap();
}
fn setup(code: &[u16]) -> System {
    let mut s = program(code);
    s.cpu_write32(CFSR - 4, 1 << 16).unwrap();
    region(&mut s, 0, 0, 0x1000873f);
    s.cpu_write32(CTRL, 5).unwrap();
    s
}
#[test]
fn data() {
    for user in [false, true] {
        for enabled in [false, true] {
            let mut s = setup(&[0x6801]);
            if !enabled {
                s.cpu_write32(CFSR - 4, 0).unwrap();
            }
            region(&mut s, 1, 0, 0x0300003f);
            region(&mut s, 15, RAM, if user { 0x01000009 } else { 9 });
            s.cpu_mut().r[0] = RAM;
            s.cpu_mut().set_control(user as u8);
            assert!(s.step_one(), "{:?}", s.halt_reason());
            assert_eq!(s.cpu().exception_number, if enabled { 4 } else { 3 });
            assert_eq!(s.cpu_read32(CFSR), Ok(0x82));
            assert_eq!(s.cpu_read32(CFSR + 12), Ok(RAM));
            assert_eq!(
                s.cpu_read32(CFSR + 4),
                Ok(if enabled { 0 } else { 1 << 30 })
            );
        }
    }
}
#[test]
fn fetch() {
    for pc in [0x08000120, 0x0800011e] {
        let mut s = setup(&[0xbf00]);
        s.bus_mut().load_flash(0x11e, &[0xbf, 0xf3, 0x4f, 0x8f]);
        s.cpu_mut().set_pc(pc);
        region(&mut s, 1, 0x08000120, 0x13000009);
        assert!(s.step_one());
        assert_eq!(s.cpu_read32(CFSR), Ok(1));
        assert_eq!(s.cpu().exception_number, 4);
    }
}
#[test]
fn stack() {
    for pop in [false, true] {
        let mut s = setup(&[0xdf00]);
        s.cpu_mut().set_sp_process(RAM + 32);
        s.cpu_mut().set_control(2);
        if pop {
            assert!(s.step_one());
            assert!(s.step_one());
        }
        region(&mut s, 1, RAM, 9);
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(s.cpu_read32(CFSR), Ok(if pop { 8 } else { 16 }));
    }
}
#[test]
fn next_fetch_and_restore() {
    for enabled in [false, true] {
        let mut s = setup(&[0x6001, 0x2201, 0xe7fe]);
        let attr = 0x13000009;
        if !enabled {
            s.cpu_write32(CTRL, 0).unwrap();
            region(&mut s, 1, 0x08000100, attr);
        } else {
            region(&mut s, 1, 0x08000100, 0x03000009);
        }
        s.cpu_mut().r[..2].copy_from_slice(if enabled {
            &[CTRL + 12, 0x13000009]
        } else {
            &[CTRL, 5]
        });
        let mut b = s.fork().unwrap();
        assert!(s.step_one());
        let mut restored = System::new(None);
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        assert!(restored.step_one());
        assert!(s.step_one());
        b.run_until(Tick(2));
        assert_eq!(s.cpu_read32(CFSR), Ok(1));
        assert_eq!(s.cpu().r[2], 0);
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
        assert!(s.save_state().unwrap() == restored.save_state().unwrap());
    }
}

#[test]
fn restore_between_rbar_and_rasr_stores() {
    let mut s = setup(&[0x6001, 0x6042, 0x681c]);
    region(&mut s, 1, RAM, 0x03000017);
    s.cpu_mut().r[..4].copy_from_slice(&[CTRL + 8, RAM + 0x100, 15, RAM + 0x100]);
    assert!(s.step_one());
    assert_eq!(s.cpu_read32(CTRL + 8), Ok(RAM + 0x101));
    let mut restored = System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    for system in [&mut s, &mut restored] {
        assert!(system.step_one());
        assert_eq!(system.cpu_read32(CTRL + 12), Ok(15));
        assert!(system.step_one());
        assert_eq!(system.cpu().exception_number, 4);
        assert_eq!(system.cpu_read32(CFSR + 12), Ok(RAM + 0x100));
    }
    assert!(s.save_state().unwrap() == restored.save_state().unwrap());
}

#[test]
fn invalid_configuration_halts_at_store() {
    for (address, value, reason) in [
        (CTRL, 2, "HFNMIENA"),
        (CTRL + 4, 16, "RNR"),
        (CTRL + 12, 7, "SIZE"),
    ] {
        let mut s = setup(&[0x6001, 0x2201]);
        s.cpu_mut().r[..2].copy_from_slice(&[address, value]);
        s.run_until(Tick(2));
        let halt = s.halt_reason().unwrap();
        assert!(
            halt.contains(reason) && halt.contains("0x08000100"),
            "{halt}"
        );
        assert_eq!(s.executed_instructions(), 1);
    }
}

#[test]
fn lazy_fp_uses_frame_owner() {
    let mut s = setup(&[0xdf00]);
    s.cpu_write32(0xe000ed88, 0xf00000).unwrap();
    s.cpu_write32(0xe000ed1c, 0x80000000).unwrap();
    s.bus_mut().load_flash(0x200, &[0xb0, 0xee, 0x40, 0x0a]); // VMOV.F32 s0,s0
    region(&mut s, 1, 0, 0x0300003f);
    s.cpu_mut().set_sp_process(RAM + 104);
    s.cpu_mut().set_control(7);
    assert!(s.step_one());
    assert_eq!(s.cpu_read32(0xe000ef38), Ok(RAM + 32));
    region(&mut s, 2, RAM + 32, 0x01000009);
    assert!(s.step_one(), "{:?}", s.halt_reason());
    assert_eq!(s.cpu_read32(CFSR), Ok(1 << 5));
    assert_eq!(s.cpu().exception_number, 4);
}
#[test]
fn unprivileged_stack_and_default_vector_map() {
    let mut s = setup(&[0xdf00]);
    region(&mut s, 1, 0, 0x0300003f);
    region(&mut s, 2, RAM, 0x01000009);
    region(&mut s, 3, 0x08000000, 11);
    s.cpu_mut().set_sp_process(RAM + 32);
    s.cpu_mut().set_control(3);
    assert!(s.step_one(), "{:?}", s.halt_reason());
    assert_eq!(s.cpu().exception_number, 4);
    assert_eq!(s.cpu_read32(CFSR), Ok(16));
}
#[test]
fn cube_background() {
    let mut s = setup(&[0x6801]);
    s.cpu_mut().r[0] = 0x60000000;
    assert!(s.step_one());
    assert_eq!(s.cpu_read32(CFSR), Ok(0x82));
    assert_eq!(s.cpu_read32(CFSR + 12), Ok(0x60000000));
}

#[test]
fn fast_paths_and_privilege_overrides() {
    use essiun_core::bus::{AccessWidth, BusAccessKind, BusError, CpuAccessMode};
    use essiun_stm32h743::{cpu_bus::CpuBus, scs::Scs};
    let mut b = bus();
    let mut scs = Scs::new();
    scs.write(CTRL + 8, RAM).unwrap();
    scs.write(CTRL + 12, 0x11000009).unwrap();
    scs.write(CTRL, 5).unwrap();
    let mut cpu = CpuBus::new(&mut b, &mut scs, true);
    let denied = BusError::AccessViolation { address: RAM };
    assert_eq!(cpu.fetch16_fast(&(), RAM + 32), Some(0));
    assert_eq!(cpu.fetch16_fast(&(), RAM), None);
    assert_eq!(cpu.fetch16(&(), RAM), Err(denied.clone()));
    cpu.set_access_mode(CpuAccessMode::Unprivileged);
    assert!(!cpu.read_words_fast(&(), RAM, &mut [0; 2]));
    assert!(!cpu.write_words_fast(&(), RAM, &[1, 2]));
    assert_eq!(
        cpu.read_exclusive(&(), RAM, AccessWidth::Word),
        Err(denied.clone())
    );
    assert_eq!(
        cpu.write_exclusive(&(), RAM, AccessWidth::Word, 1),
        Err(denied.clone())
    );
    assert_eq!(
        cpu.probe_unaligned(&(), RAM, AccessWidth::Word, BusAccessKind::Write),
        Err(denied)
    );
    cpu.set_access_mode(CpuAccessMode::Current);
    assert_eq!(cpu.read32(&(), RAM), Ok(0));
}

#[test]
fn exception_return_checks_unprivileged_psp() {
    let mut s = setup(&[0xdf00]);
    region(&mut s, 1, 0, 0x0300003f);
    s.cpu_mut().set_sp_process(RAM + 32);
    s.cpu_mut().set_control(3);
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 11);
    region(&mut s, 2, RAM, 0x01000009);
    s.run_until(Tick(3));
    assert_eq!(s.cpu_read32(CFSR), Ok(8));
}

#[test]
fn faultmask_bypasses_mpu_unless_hfnmiena() {
    let mut s = setup(&[0x6801]);
    region(&mut s, 1, RAM, 9);
    s.cpu_mut().faultmask = true;
    s.cpu_mut().r[0] = RAM;
    s.cpu_mut().r[1] = 42;
    assert!(s.step_one());
    assert_eq!(s.cpu().r[1], 0);
    s.cpu_write32(CTRL, 7).unwrap();
    assert_eq!(
        s.cpu_read32(RAM),
        Err(essiun_core::bus::BusError::AccessViolation { address: RAM })
    );
}

fn compare_batch(mut s: System, ticks: u64, exits: u64) {
    let mut b = s.fork().unwrap();
    for _ in 0..ticks {
        assert!(s.step_one(), "{:?}", s.halt_reason());
    }
    b.run_until(Tick(ticks));
    assert_eq!(s.cpu_read32(CFSR), Ok(0x82));
    assert_eq!(s.cpu_read32(CFSR + 12), Ok(RAM + 32));
    assert!(s.save_state().unwrap() == b.save_state().unwrap());
    assert_eq!(b.batch_exits(), exits);
    assert!(b.batched_ticks() >= 2);
}

#[test]
fn checked_batch_stm_alias_replaces_enabled_region() {
    // NOP, STMIA r0!, {r1,r2}, LDR r4,[r3], LDR r5,[r3,#32]
    let mut s = setup(&[0xbf00, 0xc006, 0x681c, 0x6a1d]);
    region(&mut s, 2, RAM, 15);
    s.cpu_mut().r[..4].copy_from_slice(&[CTRL + 16, RAM + 0x32, 9, RAM]);
    compare_batch(s, 4, 2);
}

#[test]
fn checked_batch_faultmask_toggle() {
    // NOP, CPSID F, LDR r1,[r0], CPSIE F, LDR r2,[r0]
    let mut s = setup(&[0xbf00, 0xb671, 0x6801, 0xb661, 0x6802]);
    region(&mut s, 2, RAM + 32, 9);
    s.cpu_mut().r[0] = RAM + 32;
    compare_batch(s, 5, 3);
}

#[test]
fn checked_batch_drops_privilege() {
    // MOVS r1,#1, MSR CONTROL,r1, LDR r2,[r0]
    let mut s = setup(&[0x2101, 0xf381, 0x8814, 0x6802]);
    region(&mut s, 1, 0, 0x0300003f);
    region(&mut s, 2, RAM + 32, 0x01000009);
    s.cpu_mut().r[0] = RAM + 32;
    compare_batch(s, 3, 2);
}

#[test]
fn m7_external_ppb_requires_privilege_even_with_mpu_disabled() {
    use essiun_core::bus::BusError;
    use essiun_stm32h743::{cpu_bus::CpuBus, scs::Scs};
    let mut b = bus();
    let mut scs = Scs::new();
    let mut cpu = CpuBus::new(&mut b, &mut scs, false);
    for address in [0xe0040000, 0xe00ffffc] {
        assert_eq!(
            cpu.read32(&(), address),
            Err(BusError::PrivilegeViolation { address })
        );
    }
    assert!(!matches!(
        cpu.read32(&(), 0xe0100000),
        Err(BusError::PrivilegeViolation { .. })
    ));
}

#[test]
fn executable_fmc_fetch_reaches_unmodelled_memory() {
    let mut s = setup(&[0xbf00]);
    region(&mut s, 1, 0xc0000000, 0x03000009);
    s.cpu_mut().set_pc(0xc0000000);
    s.run_until(Tick(1));
    assert!(
        s.halt_reason()
            .is_some_and(|r| r.contains("FMC external memory"))
    );
}

#[test]
fn executable_unmapped_device_fetch_is_ibuserr() {
    let mut s = setup(&[0xbf00]);
    region(&mut s, 1, 0xa0000000, 0x03000009);
    s.cpu_mut().set_pc(0xa0000000);
    assert!(s.step_one());
    assert_eq!(s.cpu_read32(CFSR), Ok(1 << 8));
}

#[test]
fn checked_usart_poll_stays_in_batch_without_fast_forward() {
    // TC remains low through the limit, so polling needs no event boundary.
    let mut s = setup(&[0x60c1, 0x6802, 0x0652, 0xd5fc, 0xe7fa]);
    serial(&mut s, 9);
    s.cpu_mut().r[..2].copy_from_slice(&[U + 28, 65]);
    s.run_until(Tick(500));
    assert_eq!(s.current_tick(), Tick(500));
    assert_eq!(s.poll_proof_attempts(), 0);
    assert_eq!(s.poll_ff_ticks(), 0);
    assert_eq!(s.batched_ticks(), 499);
    assert_eq!(s.batch_exits(), 2);
}

#[test]
fn exception_return_resamples_mpu_after_handler_changes_ctrl() {
    for enabled_on_return in [false, true] {
        let mut s = setup(&[0xdf00, 0xbf00]);
        s.cpu_mut().set_sp_process(RAM + 32);
        s.cpu_mut().set_control(2);
        if enabled_on_return {
            s.cpu_write32(CTRL, 0).unwrap();
        }
        assert!(s.step_one());
        assert_eq!(s.cpu().exception_number, 11);
        region(&mut s, 1, RAM, 9);
        s.cpu_write32(CTRL, if enabled_on_return { 5 } else { 0 })
            .unwrap();
        assert!(s.step_one());
        assert!(s.step_one());
        assert_eq!(
            s.cpu_read32(CFSR),
            Ok(if enabled_on_return { 8 } else { 0 })
        );
        if !enabled_on_return {
            assert_eq!(s.cpu().exception_number, 0);
            assert_eq!(s.cpu().pc(), 0x0800_0102);
        }
    }
}

#[test]
fn step_one_observes_direct_scs_writes() {
    let mut s = setup(&[0x2101, 0x2102]);
    region(&mut s, 1, 0x08000100, 0x13000009);
    s.scs_mut().write(CTRL, 0).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().r[1], 1);
    s.scs_mut().write(CTRL, 5).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().r[1], 1);
    assert_eq!(s.cpu_read32(CFSR), Ok(1));
}
include!("../../stm32-mainline/tests/support/mpu_limits.rs");
use essiun_stm32h743::memory_map::FLASH_SIZE;
const CODE: u32 = 0x08000100;
include!("../../stm32-mainline/tests/support/mpu_windows.rs");
const UNMODELLED: u32 = 0x40002400;

#[test]
fn memmanage_on_overflowing_process_stack() {
    let mut s = setup(&[0x6001]);
    region(&mut s, 1, 0, 0x0300003f);
    region(&mut s, 15, RAM, 9);
    s.cpu_mut().r[0] = RAM;
    s.cpu_mut().set_sp_process(RAM + 32);
    s.cpu_mut().set_control(3);
    assert!(s.step_one(), "{:?}", s.halt_reason());
    assert_eq!(s.cpu().exception_number, 4);
    assert_eq!(s.cpu_read32(CFSR).unwrap() & 0x12, 0x12);
    assert_eq!(s.cpu_read32(CFSR + 4), Ok(0));
}
