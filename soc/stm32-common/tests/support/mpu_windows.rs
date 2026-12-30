fn checked_guest(words: &[u16]) -> System {
    let mut s = program(words);
    s.cpu_write32(CFSR - 4, 1 << 16).unwrap();
    s.cpu_write32(RAM, 42).unwrap();
    region(&mut s, 0, 0, 0x0300003f);
    s.cpu_write32(CTRL, 5).unwrap();
    s.cpu_mut().r[0] = RAM;
    s
}

fn compare_steps(s: &mut System, n: u64, status: u32, address: u32) {
    let mut batch = checked_guest(&[]);
    assert_eq!(batch.cpu_read32(RAM), Ok(42));
    batch.restore_state(&s.save_state().unwrap()).unwrap();
    for _ in 0..n {
        assert!(s.step_one(), "{:?}", s.halt_reason());
    }
    batch.run_until(Tick(n));
    assert!(s.save_state().unwrap() == batch.save_state().unwrap());
    assert_eq!(s.cpu().exception_number, if status == 0 { 0 } else { 4 });
    assert_eq!(s.cpu_read32(CFSR), Ok(status));
    assert_eq!(s.cpu_read32(CFSR + 12), Ok(address));
}

fn stacked_pc(s: &mut System) -> u32 {
    let a = s.cpu().sp() + 24;
    s.cpu_read32(a).unwrap()
}

#[test]
fn guest_revokes_warm_region() {
    for xn in [false, true] {
        // Two iterations of LDR, SUBS, BNE precede the RASR store.
        let mut s = checked_guest(&[0x6801, 0x3c01, 0xd1fc, 0x6013, 0x6805]);
        region(&mut s, 1, if xn { CODE } else { RAM }, 0x03000009);
        s.cpu_mut().r[2..5].copy_from_slice(&[CTRL + 12, if xn { 0x13000009 } else { 9 }, 2]);
        if xn {
            compare_steps(&mut s, 8, 1, 0)
        } else {
            compare_steps(&mut s, 8, 0x82, RAM)
        }
        assert_eq!(s.cpu().r[1], 42);
        assert_eq!(s.cpu().r[5], 0);
        assert_eq!(stacked_pc(&mut s), CODE + 8);
    }
}

#[test]
fn guest_changes_access_context() {
    for masked in [false, true] {
        let mut s = checked_guest(if masked {
            &[0xb671, 0x6801, 0xb661, 0x6802]
        } else {
            &[0x6801, 0x2301, 0xf383, 0x8814, 0x6802]
        });
        region(&mut s, 1, RAM, if masked { 9 } else { 0x01000009 });
        compare_steps(&mut s, 4, 0x82, RAM);
        assert_eq!(&s.cpu().r[1..3], &[42, 0]);
    }
}

#[test]
fn instruction_width_at_window_end() {
    for end in [CODE + 32, 0x08000000 + FLASH_SIZE] {
        for wide in [false, true] {
            let mut s = checked_guest(&[]);
            region(&mut s, 1, end, 0x13000009);
            let offset = (end - 0x08000000) as usize;
            // A preceding NOP keeps the boundary fetch inside the batch.
            s.bus_mut().load_flash(
                offset - 4,
                &[
                    0,
                    0xbf,
                    if wide { 0xbf } else { 7 },
                    if wide { 0xf3 } else { 0x21 },
                ],
            );
            if end == CODE + 32 {
                s.bus_mut().load_flash(offset, &[0x4f, 0x8f]);
            }
            s.cpu_mut().set_pc(end - 4);
            compare_steps(&mut s, if wide { 2 } else { 3 }, 1, 0);
            assert_eq!(stacked_pc(&mut s), if wide { end - 2 } else { end });
            assert_eq!(s.cpu().r[1], if wide { 0 } else { 7 });
        }
        let mut s = checked_guest(&[]);
        s.bus_mut().load_flash(
            (end - 0x08000000 - 6) as usize,
            &[0, 0xbf, 0xbf, 0xf3, 0x4f, 0x8f],
        );
        region(&mut s, 1, end, 0x13000009);
        s.cpu_mut().set_pc(end - 6);
        compare_steps(&mut s, 2, 0, 0);
        assert_eq!(s.cpu().pc(), end);
    }
}

#[test]
fn multiword_preflight_at_region_boundary() {
    for load in [false, true] {
        for ctrl in [0, 5, 1] {
            let mut s = checked_guest(&[0xbf00, if load { 0xc81e } else { 0xc01e }]);
            for i in 0..4 {
                s.cpu_write32(RAM + 24 + i * 4, 10 + i).unwrap();
            }
            region(&mut s, 1, RAM + 32, if ctrl == 1 { 9 } else { 0x03000009 });
            s.cpu_write32(CTRL, ctrl).unwrap();
            s.cpu_mut().r[..5].copy_from_slice(&[RAM + 24, 1, 2, 3, 4]);
            if ctrl == 1 {
                compare_steps(&mut s, 2, 0x82, RAM + 32);
            } else {
                compare_steps(&mut s, 2, 0, 0);
            }
            assert_eq!(s.cpu().r[0], RAM + if ctrl == 1 { 24 } else { 40 });
            assert_eq!(
                &s.cpu().r[1..5],
                if load && ctrl != 1 {
                    &[10, 11, 12, 13]
                } else {
                    &[1, 2, 3, 4]
                }
            );
            s.cpu_write32(CTRL, 0).unwrap();
            for i in 0..4 {
                assert_eq!(
                    s.cpu_read32(RAM + 24 + i * 4),
                    Ok(i + if load || ctrl == 1 { 10 } else { 1 })
                );
            }
        }
    }
}

#[test]
fn restore_replaces_warm_permissions() {
    let mut denied = checked_guest(&[0x6801]);
    region(&mut denied, 1, RAM, 9);
    let mut s = checked_guest(&[0x6801]);
    assert_eq!(s.cpu_read32(RAM), Ok(42));
    s.restore_state(&denied.save_state().unwrap()).unwrap();
    compare_steps(&mut s, 1, 0x82, RAM);
    assert_eq!(s.cpu().r[1], 0);
}

mod view_windows {
    use super::{CTRL, RAM, program};
    use mimop_core::bus::{BusAccessor, BusError, CpuAccessMode};
    use mimop_cortex_m::mainline::{cpu_bus::CpuBus, scs::Scs};

    #[test]
    fn explicit_access_modes_after_current() {
        let mut s = program(&[]);
        let mut scs = Scs::new();
        scs.write(CTRL + 8, RAM).unwrap();
        scs.write(CTRL + 12, 0x01000009).unwrap();
        scs.write(CTRL, 1).unwrap();
        let mut cpu = CpuBus::new(s.bus_mut(), &mut scs, true);
        for mode in [
            CpuAccessMode::Unprivileged,
            CpuAccessMode::LazyFp {
                privileged: false,
                negative_priority: false,
            },
            CpuAccessMode::VectorTable,
        ] {
            cpu.set_access_mode(CpuAccessMode::Current);
            assert_eq!(cpu.read32(&(), RAM), Ok(0));
            assert_eq!(
                cpu.read32(&(), RAM + 32),
                Err(BusError::AccessViolation { address: RAM + 32 })
            );
            cpu.set_access_mode(mode);
            if matches!(mode, CpuAccessMode::VectorTable) {
                assert_eq!(cpu.read32(&(), RAM + 32), Ok(0));
            } else {
                assert_eq!(
                    cpu.read32(&(), RAM),
                    Err(BusError::AccessViolation { address: RAM })
                );
            }
        }
        let mut cpu = CpuBus::new(s.bus_mut(), &mut scs, false);
        assert_eq!(
            cpu.read32(&(), RAM),
            Err(BusError::AccessViolation { address: RAM })
        );
        cpu.set_access_mode(CpuAccessMode::LazyFp {
            privileged: true,
            negative_priority: false,
        });
        assert_eq!(cpu.read32(&(), RAM), Ok(0));
    }

    #[test]
    fn mpu_multiword_fast_path_needs_a_fully_permitted_span() {
        let mut s = program(&[]);
        let mut scs = Scs::new();
        scs.write(CTRL + 8, RAM).unwrap();
        scs.write(CTRL + 12, 0x03000009).unwrap();
        scs.write(CTRL + 8, (RAM + 32) | 0x11).unwrap();
        scs.write(CTRL + 12, 0x06000009).unwrap();
        scs.write(CTRL, 1).unwrap();
        let mut cpu = CpuBus::new(s.bus_mut(), &mut scs, true);
        let mut dst = [99; 4];
        assert!(!cpu.write_words_fast(&(), RAM + 24, &[1; 4]));
        assert!(!cpu.write_words_fast(&(), RAM + 32, &[1; 4]));
        assert!(!cpu.read_words_fast(&(), RAM + 56, &mut dst));
        assert_eq!(dst, [99; 4]);
        for i in 0..6 {
            assert_eq!(cpu.read32(&(), RAM + 24 + i * 4), Ok(0));
        }
        assert!(cpu.read_words_fast(&(), RAM + 32, &mut dst));
        assert_eq!(dst, [0; 4]);
        assert!(cpu.write_words_fast(&(), RAM + 16, &[1, 2, 3, 4]));
        assert!(cpu.read_words_fast(&(), RAM + 24, &mut dst));
        assert_eq!(dst, [3, 4, 0, 0]);
    }
}

#[test]
fn lenient_retry_respects_mpu() {
    for denied in [false, true] {
        // Post-index writeback must happen exactly once on retry.
        let mut s = checked_guest(&[0xbf00, 0xf850, 0x1b04]);
        s.set_mmio_policy(mimop_core::board::MmioPolicy::Lenient);
        s.cpu_mut().r[..2].copy_from_slice(&[UNMODELLED, 99]);
        if denied {
            region(&mut s, 1, UNMODELLED, 9);
            compare_steps(&mut s, 2, 0x82, UNMODELLED);
        } else {
            compare_steps(&mut s, 2, 0, 0);
        }
        assert_eq!(s.executed_instructions(), 2);
        assert_eq!(s.lenient_mmio_warnings().len(), usize::from(!denied));
        assert_eq!(
            &s.cpu().r[..2],
            if denied {
                &[UNMODELLED, 99]
            } else {
                &[UNMODELLED + 4, 0]
            }
        );
    }
}

#[test]
fn unstack_return_priority() {
    for (nested, hfnmiena) in [(true, false), (true, true), (false, false)] {
        let mut s = checked_guest(&[0x6801]);
        for offset in [8, 12] {
            s.bus_mut()
                .load_flash(offset, &(CODE + 0x201).to_le_bytes());
        }
        s.bus_mut().load_flash(0x300, &[0, 0xbf, 0x70, 0x47]);
        s.cpu_write32(CFSR - 4, 0).unwrap();
        region(&mut s, 1, RAM, 9);
        assert!(s.step_one());
        assert_eq!(s.cpu().exception_number, 3);
        s.cpu_write32(CFSR, 0x82).unwrap();
        s.cpu_write32(CFSR + 4, 1 << 30).unwrap();
        s.cpu_write32(CFSR - 4, 1 << 16).unwrap();
        if nested {
            s.cpu_write32(0xe000_ed04, 1 << 31).unwrap();
        }
        assert!(s.step_one());
        assert_eq!(s.cpu().exception_number, if nested { 2 } else { 3 });
        assert_eq!(s.cpu().pc(), CODE + 0x202);
        let sp = s.cpu().sp();
        region(&mut s, 1, sp, 9);
        s.cpu_write32(CTRL, if hfnmiena { 7 } else { 5 }).unwrap();

        let mut batch = program(&[]);
        batch.restore_state(&s.save_state().unwrap()).unwrap();
        batch.run_until(Tick(s.current_tick().0 + 1));
        assert_eq!(s.step_one(), !hfnmiena, "{:?}", s.halt_reason());
        assert!(s.save_state().unwrap() == batch.save_state().unwrap());
        // DDI 0403E B1.5.8: only the still-active HardFault can exempt PopStack.
        if nested && !hfnmiena {
            assert_eq!(s.cpu().exception_number, 3);
            assert_eq!(s.cpu().sp(), sp + 32);
            assert_eq!(s.cpu_read32(CFSR), Ok(0));
        } else {
            assert_eq!(s.cpu().sp(), sp);
            assert_eq!(s.cpu_read32(CFSR), Ok(1 << 3));
            if nested {
                assert_eq!(s.cpu_read32(CFSR + 4), Ok(1 << 30));
                assert!(
                    s.halt_reason()
                        .unwrap()
                        .contains("lockup: unstacking fault")
                );
            } else {
                assert_eq!(s.cpu().exception_number, 4);
                assert_eq!(s.cpu_read32(CFSR + 4), Ok(0));
            }
        }
    }
}
