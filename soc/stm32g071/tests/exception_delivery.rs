use mimop_stm32g071::system::Stm32g071System;

fn boot(code: &[u8]) -> Stm32g071System {
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x40 + code.len()].copy_from_slice(code);
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s
}

#[test]
fn reset_and_sysresetreq() {
    let mut s = boot(&[0x00, 0xbf]);
    assert_eq!(s.cpu().pc, 0x0800_0040);
    s.step_one();
    assert_eq!(s.current_tick().0, 1);
    let now = s.current_tick().0;
    s.scs_mut().write(0xe000_ed0c, 0x05fa_0004, now);
    s.step_one();
    assert_eq!(s.current_tick().0, 1);
    assert_eq!(s.cpu().pc, 0x0800_0040);
}

#[test]
fn unmapped_load_pends_hardfault() {
    // ldr r0, [r1]; r1 is deliberately unmapped.
    let mut s = boot(&[0x08, 0x68]);
    s.cpu_mut().r[1] = 0x6000_0000;
    s.set_fault_policy(mimop::board::FaultPolicy::HaltBeforeDelivery);
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("Unmapped"));
}

#[test]
fn systick_and_pendsv_vector_through_scs() {
    let mut s = boot(&[0x00, 0xbf, 0xfe, 0xe7]);
    s.bus_mut()
        .load_flash(15 * 4, &0x0800_0081u32.to_le_bytes());
    s.bus_mut()
        .load_flash(14 * 4, &0x0800_0091u32.to_le_bytes());
    s.scs_mut().write(0xe000_e014, 1, 0);
    s.scs_mut().write(0xe000_e010, 7, 0);
    s.step_one();
    s.step_one();
    assert_eq!(s.cpu().pc, 0x0800_0080);
    assert_eq!(s.cpu().ipsr, 15);
    let mut p = boot(&[0x00, 0xbf]);
    p.bus_mut()
        .load_flash(14 * 4, &0x0800_0091u32.to_le_bytes());
    p.bus_mut().load_flash(0x90, &[0x00, 0xbf]);
    p.scs_mut().write(0xe000_ed04, 1 << 28, 0);
    p.step_one();
    assert_eq!(p.cpu().pc, 0x0800_0092);
    assert_eq!(p.cpu().ipsr, 14);
}

#[test]
fn svc_and_hardfault_delivery_and_lockup() {
    let mut svc = boot(&[0x00, 0xdf]);
    svc.bus_mut()
        .load_flash(11 * 4, &0x0800_0081u32.to_le_bytes());
    svc.step_one();
    assert_eq!(svc.cpu().ipsr, 11);
    let mut hf = boot(&[0x08, 0x68]);
    hf.bus_mut()
        .load_flash(3 * 4, &0x0800_0081u32.to_le_bytes());
    hf.cpu_mut().r[1] = 0x6000_0000;
    hf.step_one();
    assert_eq!(hf.cpu().ipsr, 3);
    let mut lock = boot(&[0x08, 0x68]);
    lock.bus_mut().load_flash(3 * 4, &0u32.to_le_bytes());
    lock.cpu_mut().r[1] = 0x6000_0000;
    lock.step_one();
    assert!(lock.halt_reason().unwrap().contains("lockup"));
}

#[test]
fn unaligned_load_delivers_hardfault() {
    let mut s = boot(&[0x08, 0x68]);
    s.bus_mut().load_flash(3 * 4, &0x0800_0081u32.to_le_bytes());
    s.cpu_mut().r[1] = 0x2000_0001;
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
}

#[test]
fn usart2_txe_reaches_nvic_irq28() {
    use mimop::bus::BusAccessor;
    let mut s = boot(&[0x00, 0xbf]);
    s.bus_mut()
        .load_flash((16 + 28) * 4, &0x0800_0081u32.to_le_bytes());
    s.bus_mut().load_flash(0x80, &[0x00, 0xbf]);
    s.bus_mut().write32(&(), 0x4002_103c, 1 << 17).unwrap();
    s.bus_mut().write32(&(), 0x4000_440c, 16).unwrap();
    s.bus_mut()
        .write32(&(), 0x4000_4400, 1 | 1 << 3 | 1 << 7)
        .unwrap();
    s.scs_mut().write(0xe000_e100, 1 << 28, 0);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 44);
}

#[test]
fn mpu_has_eight_regions_and_enable_succeeds() {
    let mut s = boot(&[0x08, 0x60]);
    assert_eq!(s.peek(0xe000_ed90, 4), Some(0x800));
    s.cpu_mut().r[0] = 1;
    s.cpu_mut().r[1] = 0xe000_ed94;
    s.step_one();
    assert!(!s.is_halted());
    assert_eq!(s.peek(0xe000_ed94, 4), Some(1));
}

#[test]
fn sev_event_is_consumed_by_wfe_and_wfi_sleeps() {
    let mut s = boot(&[0x40, 0xbf, 0x20, 0xbf, 0x30, 0xbf]);
    s.step_one();
    s.step_one();
    s.step_one();
    assert_eq!(s.executed_instructions(), 3);
    s.step_one();
    assert_eq!(s.executed_instructions(), 3);
    assert_eq!(s.current_tick().0, 4);
}

// DDI 0419E B1.5.8: the T bit comes from the frame, and executing with T=0 is
// a HardFault in the context returned to.
#[test]
fn return_to_a_frame_without_the_thumb_bit_faults() {
    use mimop::{board::FaultPolicy, time::Tick};
    for unprivileged in [false, true] {
        for halt in [false, true] {
            let mut s = boot(&[0x00, 0xdf, 0x07, 0x24]); // SVC; MOVS r4,#7
            for n in [3, 11] {
                s.bus_mut().load_flash(n * 4, &0x0800_0081u32.to_le_bytes());
            }
            s.bus_mut().load_flash(0x80, &[0x70, 0x47]);
            s.cpu_mut().control = unprivileged as u8;
            s.step_one();
            assert_eq!(s.cpu().ipsr, 11);
            let xpsr = s.cpu().sp() + 28;
            s.cpu_write32(xpsr, 0).unwrap();
            if halt {
                s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
            }
            s.run_until(Tick(2));
            assert_eq!(s.cpu().r[4], 0);
            if halt {
                assert_eq!(s.halt_reason(), Some("INVSTATE on exception return"));
            } else {
                assert_eq!(s.cpu().ipsr, 3);
                let pc = s.cpu().sp() + 24;
                assert_eq!(s.peek(pc, 4), Some(0x0800_0042));
            }
        }
    }
}

#[test]
fn invalid_vector_faults_before_handler_execution() {
    use mimop::{
        board::FaultPolicy,
        exec_observe::{ExecEvent, RecordingObserver},
        state::SaveState,
        time::Tick,
    };
    const BAD: u32 = 0x0800_0080;
    const HF: u32 = 0x0800_0090;
    for n in [14u8, 11, 15, 20] {
        for (mpu, control) in [(false, 0), (true, 0), (false, 1), (true, 1)] {
            for policy in [FaultPolicy::Deliver, FaultPolicy::HaltBeforeDelivery] {
                let machine = || {
                    let mut s = boot(&[0, if n == 11 { 0xdf } else { 0xbf }, 0xfe, 0xe7]);
                    s.bus_mut()
                        .load_flash(usize::from(n) * 4, &BAD.to_le_bytes());
                    s.bus_mut().load_flash(12, &(HF | 1).to_le_bytes());
                    s.bus_mut().load_flash(0x80, &[7, 0x24, 0xfe, 0xe7]);
                    s.bus_mut().load_flash(0x90, &[0xfe, 0xe7]);
                    match n {
                        14 => s.cpu_write32(0xe000_ed04, 1 << 28).unwrap(),
                        15 => s.cpu_write32(0xe000_ed04, 1 << 26).unwrap(),
                        20 => {
                            s.cpu_write32(0xe000_e100, 1 << 4).unwrap();
                            s.cpu_write32(0xe000_e200, 1 << 4).unwrap();
                        }
                        _ => {}
                    }
                    if mpu {
                        s.cpu_write32(0xe000_ed9c, 0x0800_0000).unwrap();
                        s.cpu_write32(0xe000_eda0, 0x0300_000f).unwrap();
                        s.cpu_write32(0xe000_ed9c, 0x2000_8011).unwrap();
                        s.cpu_write32(0xe000_eda0, 0x0300_0017).unwrap();
                        s.cpu_write32(0xe000_ed94, 5).unwrap();
                    }
                    s.cpu_mut().control = control;
                    s.set_fault_policy(policy);
                    s
                };
                let mut steps = machine();
                steps.step_one();
                assert_eq!(steps.cpu().r[4], 0);
                let mut observed = machine();
                let mut obs = RecordingObserver::default();
                observed.step_one_observed(&mut obs);
                let entries: Vec<_> = obs
                    .events
                    .iter()
                    .filter_map(|e| match *e {
                        ExecEvent::ExceptionEntry {
                            exception,
                            return_pc,
                            handler_pc,
                            ..
                        } => Some((exception, return_pc, handler_pc)),
                        _ => None,
                    })
                    .collect();
                let ret = if n == 11 { 0x0800_0042 } else { 0x0800_0040 };
                let mut expected = vec![(u16::from(n), ret, BAD)];
                if policy == FaultPolicy::Deliver {
                    assert_eq!(steps.cpu().ipsr, 3);
                    let sp = steps.cpu().sp();
                    assert_eq!(steps.peek(sp + 24, 4), Some(BAD));
                    assert_eq!(steps.peek(sp + 28, 4).unwrap() & 0x0100_003f, u32::from(n));
                    expected.push((3, BAD, HF));
                } else {
                    assert_eq!(
                        steps.halt_reason(),
                        Some("invalid exception vector Thumb state")
                    );
                    assert_eq!(steps.cpu().ipsr, n);
                    assert_eq!(steps.cpu().sp(), 0x2000_8fe0);
                }
                assert_eq!(entries, expected);
                let mut chunked = machine();
                chunked.run_until(Tick(1));
                for other in [&observed, &chunked] {
                    assert!(steps.save_state().unwrap() == other.save_state().unwrap());
                }
                for _ in 1..8 {
                    steps.step_one();
                }
                let mut batch = machine();
                for other in [&mut batch, &mut chunked] {
                    other.run_until(Tick(8));
                    assert!(steps.snapshot() == other.snapshot());
                    assert!(steps.save_state().unwrap() == other.save_state().unwrap());
                }
            }
        }
    }
}

#[test]
fn exception_entry_and_return_set_wfe_event_register() {
    for control in [0, 1] {
        let setup = || {
            let mut s = boot(&[0, 0xdf, 0x20, 0xbf, 0x20, 0xbf]);
            s.cpu_mut().control = control;
            s.bus_mut()
                .load_flash(11 * 4, &0x0800_0081u32.to_le_bytes());
            s.bus_mut().load_flash(0x80, &[0x20, 0xbf, 0x70, 0x47]);
            s
        };
        let mut s = setup();
        for (ipsr, event, sleeping) in [
            (11, true, false),
            (11, false, false),
            (0, true, false),
            (0, false, false),
            (0, false, true),
        ] {
            assert!(s.step_one());
            let snap = s.snapshot();
            assert_eq!(
                (s.cpu().ipsr, snap.event, snap.sleeping.is_some()),
                (ipsr, event, sleeping)
            );
        }
        let mut batched = setup();
        batched.run_until(s.current_tick());
        assert!(batched.snapshot() == s.snapshot());
    }
}

#[test]
fn tail_chain_sets_wfe_event_register() {
    let setup = || {
        let mut s = boot(&[0x20, 0xbf, 0x20, 0xbf]);
        for n in [14, 17] {
            s.bus_mut().load_flash(n * 4, &0x0800_0081u32.to_le_bytes());
        }
        s.bus_mut().load_flash(0x80, &[0x20, 0xbf, 0x70, 0x47]);
        s.scs_mut().write(0xe000_ed20, 0xc0 << 16, 0);
        s.scs_mut().write(0xe000_ed04, 1 << 28, 0);
        s.scs_mut().write(0xe000_e100, 2, 0);
        s.scs_mut().write(0xe000_e200, 2, 0);
        s
    };
    let mut s = setup();
    for (ipsr, event, sleeping) in [
        (17, false, false),
        (14, true, false),
        (14, false, false),
        (0, true, false),
        (0, false, false),
        (0, false, true),
    ] {
        assert!(s.step_one());
        let snap = s.snapshot();
        assert_eq!(
            (s.cpu().ipsr, snap.event, snap.sleeping.is_some()),
            (ipsr, event, sleeping)
        );
    }
    let mut batched = setup();
    batched.run_until(s.current_tick());
    assert!(batched.snapshot() == s.snapshot());
}

#[test]
fn denied_unstack_sets_event_only_when_hardfault_is_taken() {
    for psp in [false, true] {
        let mut s = boot(&[0, 0xdf]);
        for n in [3, 11] {
            s.bus_mut().load_flash(n * 4, &0x0800_0081u32.to_le_bytes());
        }
        s.bus_mut().load_flash(0x80, &[0x20, 0xbf, 0x70, 0x47]);
        s.cpu_mut().control = if psp { 3 } else { 1 };
        s.cpu_mut().sp_process = 0x2000_8000;
        assert!(s.step_one());
        assert!(s.step_one());
        assert!(!s.snapshot().event);
        // PRIVDEFENA allows the handler fetch but denies the unprivileged frame.
        s.cpu_write32(0xe000_ed94, 5).unwrap();
        s.step_one();
        assert_eq!(s.snapshot().event, psp);
        if psp {
            assert_eq!(s.cpu().ipsr, 3);
        } else {
            assert!(s.halt_reason().unwrap().contains("lockup"));
        }
    }
}

#[test]
fn exti_event_only_wakes_wfe() {
    use mimop_stm32g071::gpio::PortId;
    for hint in [0x30, 0x20] {
        let mut s = boot(&[hint, 0xbf, 7, 0x20]);
        s.bus_mut().gpio[0].write(0, 0xebff_fffc, u32::MAX);
        s.bus_mut().exti.write(0, 1, u32::MAX);
        s.bus_mut().exti.write(0x84, 1, u32::MAX);
        s.bus_mut().set_external(PortId::A, 0, Some(false));
        s.step_one();
        assert!(s.is_sleeping());
        s.bus_mut().set_external(PortId::A, 0, Some(true));
        s.step_one();
        assert!(s.snapshot().event);
        assert_eq!(s.is_sleeping(), hint == 0x30);
    }
}

#[test]
fn disabled_irq_sevonpend_only_wakes_wfe() {
    for hint in [0x30, 0x20] {
        let mut s = boot(&[hint, 0xbf, 7, 0x20]);
        s.scs_mut().write(0xe000_ed10, 16, 0);
        s.step_one();
        assert!(s.is_sleeping());
        s.scs_mut().write(0xe000_e200, 1, 1);
        s.step_one();
        assert!(s.snapshot().event);
        assert_eq!(s.is_sleeping(), hint == 0x30);
    }
}

#[test]
fn masked_systick_sleep() {
    use mimop::time::Tick;
    for (hint, sevonpend, asleep) in [
        (0x20, false, true),
        (0x30, false, false),
        (0x20, true, false),
    ] {
        let make = || {
            let mut s = boot(&[hint, 0xbf, 7, 0x20, 0xfe, 0xe7]);
            s.bus_mut().load_flash(60, &0x0800_0081u32.to_le_bytes());
            s.bus_mut().load_flash(0x80, &[0xfe, 0xe7]);
            s.cpu_mut().primask = true;
            s.scs_mut().write(0xe000_ed10, u32::from(sevonpend) << 4, 0);
            s.scs_mut().write(0xe000_e014, 7, 0);
            s.scs_mut().write(0xe000_e010, 7, 0);
            s
        };
        let mut s = make();
        for _ in 0..4 {
            s.step_one();
        }
        assert!(s.is_sleeping());
        let mut fork = Stm32g071System::from_state(s.to_state().unwrap()).unwrap();
        let mut batch = make();
        for _ in 4..10 {
            s.step_one();
        }
        for other in [&mut fork, &mut batch] {
            other.run_until(Tick(10));
            assert!(other.snapshot() == s.snapshot());
        }
        assert_eq!(s.is_sleeping(), asleep);
        assert_eq!(s.cpu().ipsr, 0);
        assert_eq!(s.cpu().r[0], if asleep { 0 } else { 7 });
        for system in [&mut s, &mut fork, &mut batch] {
            system.cpu_mut().primask = false;
            system.step_one();
            assert_eq!(system.cpu().ipsr, 15);
        }
        assert!(fork.snapshot() == s.snapshot() && batch.snapshot() == s.snapshot());
    }
}

// RM0444 §§8.1.2, 21.3.16, 25.4.13. System break bypasses the BKIN enable.
#[test]
fn lockup_break_survives_restore_and_cannot_be_disconnected() {
    use mimop::{state::SaveState, time::Tick};
    use mimop_stm32g071::tim::{TimId, reg};
    for connected in [false, true] {
        let mut code = [0; 66];
        for op in code[..64].as_chunks_mut::<2>().0 {
            op.copy_from_slice(&[0, 0xbf]);
        }
        code[64..].copy_from_slice(&[8, 0x68]);
        let mut s = boot(&code);
        s.bus_mut().load_flash(12, &[0; 4]);
        s.cpu_mut().r[1] = 0x6000_0000;
        s.cpu_write32(0x4002_1040, 0x70801).unwrap();
        s.cpu_write32(0x4001_0018, if connected { 9 } else { 0 })
            .unwrap();
        let ids = [TimId::One, TimId::Fifteen, TimId::Sixteen, TimId::Seventeen];
        for id in ids {
            s.cpu_write32(id.base() + reg::BDTR, 0x8000).unwrap();
            s.cpu_write32(id.base() + reg::DIER, 128).unwrap();
            s.cpu_write32(id.base(), 1).unwrap();
        }
        s.run_until(Tick(5));
        let mut fast = boot(&code);
        fast.bus_mut().load_flash(12, &[0; 4]);
        fast.restore_state(&s.save_state().unwrap()).unwrap();
        for sys in [&mut s, &mut fast] {
            sys.cpu_write32(0x4001_0018, 0).unwrap();
        }
        let mut seed = 71u32;
        while s.halt_reason().is_none() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let end = Tick(s.current_tick().0 + 1 + (seed >> 29) as u64);
            assert!(end.0 < 60);
            while s.current_tick() < end && s.halt_reason().is_none() {
                s.step_one();
            }
            fast.run_until(end);
            assert_eq!(s.current_tick(), fast.current_tick());
            assert_eq!(s.halt_reason(), fast.halt_reason());
        }
        for sys in [&mut s, &mut fast] {
            assert!(sys.halt_reason().unwrap().contains("lockup"));
            for id in ids {
                let t = &sys.bus().tim[id.index()];
                assert_eq!(t.peek(reg::BDTR) & 0x8000 != 0, !connected);
                assert_eq!(t.break_irq(), connected);
                let flag = if id == TimId::One { 8192 } else { 128 };
                assert_eq!(t.peek(reg::SR) & 0x2180, if connected { flag } else { 0 });
            }
            // Clearing an ECC flag must not release the lockup break.
            assert!(sys.inject_flash_ecc(0x0800_0008, true));
            sys.cpu_write32(0x4002_2018, 1 << 31).unwrap();
            for id in ids {
                sys.cpu_write32(id.base() + reg::BDTR, 0x8000).unwrap();
                let moe = sys.bus().tim[id.index()].peek(reg::BDTR) & 0x8000 != 0;
                assert_eq!(moe, !connected);
            }
        }
    }
}

// RM0444 §8.1.2. PVD protection persists across a write of zero to the lock.
#[test]
fn pvd_break_lock() {
    let mut s = boot(&[0, 0xbf]);
    let cfg = 0x4001_0018;
    let pwr = 0x4000_7004;
    for (a, v) in [
        (0x4002_1040, 1),
        (0x4002_103c, 1 << 28),
        (pwr, 0x7f),
        (cfg, 4),
        (cfg, 0),
        (pwr, 0),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert_eq!(s.cpu_read32(cfg), Ok(4));
    assert_eq!(s.cpu_read32(pwr), Ok(0x7f));
}
