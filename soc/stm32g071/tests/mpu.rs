use essiun_core::{
    board::{FaultPolicy, MmioPolicy},
    debug::DebugTarget,
    state::SaveState,
    time::Tick,
};
use essiun_stm32g071::system::Stm32g071System as System;

const PC: u32 = 0x2000_0100;
const DATA: u32 = 0x2000_0300;
const SP: u32 = 0x2000_8000;
const CTRL: u32 = 0xe000_ed94;
const RW: u32 = 0x0300_000f;

fn load(s: &mut System, a: u32, bytes: &[u8]) {
    assert_eq!(s.write_memory(a, bytes), bytes.len());
}

fn program(code: &[u16]) -> System {
    let mut s = System::new(None);
    load(
        &mut s,
        PC,
        &code
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    s.cpu_mut().pc = PC;
    s.cpu_mut().sp_main = SP;
    s.cpu_mut().r[1] = DATA;
    s.cpu_write32(0xe000_ed08, PC - 256).unwrap();
    for n in [3, 11, 15, 16] {
        s.cpu_write32(PC - 256 + n * 4, PC + 65).unwrap();
    }
    load(&mut s, PC + 64, &[0x70, 0x47]);
    s
}

fn region(s: &mut System, n: u32, a: u32, attr: u32) {
    s.cpu_write32(CTRL + 8, a | 16 | n).unwrap();
    s.cpu_write32(CTRL + 12, attr).unwrap();
}

fn enable(s: &mut System, v: u32) {
    s.cpu_write32(CTRL, v).unwrap();
}

#[test]
fn subword_mpu_access_reports_alignment() {
    for op in [0x7808, 0x8808, 0x7008, 0x8008] {
        let mut s = program(&[op]);
        s.cpu_mut().r[1] = CTRL;
        s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        s.step_one();
        assert!(s.halt_reason().unwrap().contains("Alignment"));
    }
}

#[test]
fn access_permissions_for_both_privilege_levels() {
    for ap in [0, 1, 2, 3, 5, 6, 7] {
        for user in [false, true] {
            for op in [0x6808, 0x6008, 0xbf00] {
                let mut s = program(&[op]);
                region(&mut s, 0, PC, RW);
                region(
                    &mut s,
                    1,
                    if op == 0xbf00 { PC } else { DATA },
                    ap << 24 | 15,
                );
                s.cpu_mut().control = user as u8;
                enable(&mut s, 1);
                s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
                s.step_one();
                let allowed = if op == 0x6008 {
                    ap == 3 || (!user && (ap == 1 || ap == 2))
                } else {
                    ap != 0 && (!user || !matches!(ap, 1 | 5))
                };
                assert_eq!(
                    !s.is_halted(),
                    allowed,
                    "{ap} {user} {op:x} {:?}",
                    s.halt_reason()
                );
            }
        }
    }
}

#[test]
fn highest_region_wins_unless_subregion_disabled() {
    for (attr, ctrl, ok) in [
        (15, 5, false),
        (15 | 1 << 8, 1, true),
        (RW | 1 << 28, 5, false),
        (15 | 1 << 8, 5, true),
    ] {
        let mut s = program(&[0xbf00]);
        if ctrl == 1 {
            region(&mut s, 0, PC, RW);
        }
        region(&mut s, 7, PC, attr);
        enable(&mut s, ctrl);
        s.step_one();
        assert_eq!(s.cpu().ipsr == 0, ok);
    }
}

#[test]
fn bl_second_halfword_outside_region() {
    let mut s = program(&[]);
    s.cpu_mut().pc = PC + 254;
    load(&mut s, PC + 254, &[0, 0xf0, 0, 0xf8]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    s.step_one();
    let r = s.halt_reason().unwrap();
    assert!(r.contains("0x20000200") && s.cpu().pc == PC + 254, "{r}");
}

#[test]
fn unprivileged_ppb_and_special_registers() {
    for op in [0x6808, 0x6008] {
        let mut s = program(&[0xf380, 0x8814, op]);
        s.cpu_mut().r[0] = 1;
        s.cpu_mut().r[1] = CTRL + 4;
        s.run_until(Tick(2));
        assert_eq!(s.cpu().ipsr, 3);
        assert_eq!(s.peek(SP - 8, 4), Some(PC + 4));
        assert_eq!(s.peek(CTRL + 4, 4), Some(0));
    }
    let mut s = program(&[
        0xf380, 0x8814, 0xb672, 0xf3ef, 0x8208, 0xf383, 0x8814, 0x6808,
    ]);
    s.cpu_mut().r[0] = 1;
    s.cpu_mut().r[1] = DATA;
    s.run_until(Tick(5));
    assert_eq!(s.cpu().r[2], 0);
    assert!(!s.cpu().primask);
    assert_eq!(s.cpu().control, 1);
    assert_eq!(s.cpu().ipsr, 0);
    s.cpu_mut().pc = PC + 14;
    region(&mut s, 0, PC, RW);
    enable(&mut s, 5);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
}

#[test]
fn multiword_fault_restores_registers() {
    for op in [0xb403, 0xbc03, 0xc203, 0xca03, 0xca0c] {
        let mut s = program(&[op]);
        s.cpu_mut().r[2] = DATA - 4;
        s.cpu_mut().r[0] = 42;
        s.cpu_mut().sp_main = if op == 0xb403 { DATA + 4 } else { DATA - 4 };
        let before = s.cpu().clone();
        region(&mut s, 0, DATA, 15);
        enable(&mut s, 5);
        s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        s.step_one();
        assert!(s.is_halted());
        assert_eq!(s.cpu().r, before.r);
        assert_eq!(s.cpu().sp_main, before.sp_main);
    }
}

#[test]
fn unpredictable_configuration_stops_under_all_policies() {
    for (off, val, msg) in [
        (0, 2u32, "HFNMIENA"),
        (4, 8, "RNR"),
        (8, 24, "RBAR"),
        (12, 1, "SIZE"),
        (12, 0x400000f, "AP"),
    ] {
        for policy in [FaultPolicy::Deliver, FaultPolicy::HaltBeforeDelivery] {
            for mmio in [MmioPolicy::Strict, MmioPolicy::Lenient] {
                for batch in [false, true] {
                    for ctrl in [0, 5] {
                        // RASR attributes are validated on enable for a disabled MPU.
                        if off == 12 && ctrl == 0 {
                            continue;
                        }
                        let mut s = program(&[0x6008]);
                        enable(&mut s, ctrl);
                        s.set_fault_policy(policy);
                        s.set_mmio_policy(mmio);
                        s.cpu_mut().r[1] = CTRL + off;
                        s.cpu_mut().r[0] = val;
                        let before = s.scs().mpu().clone();
                        assert_eq!(s.write_memory(CTRL + off, &val.to_le_bytes()), 0);
                        assert!(matches!(
                            s.cpu_write32(CTRL + off, val),
                            Err(essiun_core::bus::BusError::AccessViolation { .. })
                        ));
                        assert!(!s.is_halted());
                        assert_eq!(&before, s.scs().mpu());
                        if batch {
                            s.run_until(Tick(4))
                        } else {
                            s.step_one();
                        }
                        assert_eq!(s.cpu().pc, PC);
                        assert_eq!(s.scs().scb.pending(), 0);
                        assert_eq!(&before, s.scs().mpu());
                        let r = s.halt_reason().unwrap();
                        for part in [msg, " at PC=0x20000100, tick=0"] {
                            assert!(r.contains(part), "{r}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn debugger_step_fork_restore_and_reset() {
    let mut s = program(&[0x3001, 0xe7fd]);
    enable(&mut s, 5);
    s.single_step(0);
    assert_eq!(s.cpu().r[0], 1);
    let mut s = program(&[0x3001, 0xe7fd]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.step_one();
    let mut f = s.fork().unwrap();
    let mut r = System::new(None);
    r.restore_state(&s.save_state().unwrap()).unwrap();
    for x in [&mut s, &mut f, &mut r] {
        x.run_until(Tick(50));
    }
    assert_eq!(s.save_state().unwrap(), f.save_state().unwrap());
    assert_eq!(s.save_state().unwrap(), r.save_state().unwrap());
    assert_eq!(s.cpu().r[0], 25);
    s.bus_mut().load_flash(4, &(PC | 1).to_le_bytes());
    s.reset().unwrap();
    assert_eq!(s.peek(CTRL, 4), Some(0));
}

#[test]
fn denied_stack_on_svc_irq_and_fault_enters_hardfault() {
    for op in [0xdf00, 0xbf00, 0x6808] {
        let mut s = program(&[op]);
        if op == 0xbf00 {
            s.cpu_write32(0xe000_e100, 1).unwrap();
            s.cpu_write32(0xe000_e200, 1).unwrap();
        }
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        s.step_one();
        assert_eq!(s.cpu().ipsr, 3);
        assert_eq!(s.cpu().sp_main, SP - 32);
        assert_eq!(s.peek(SP - 4, 4), Some(0));
    }
}

#[test]
fn hfnmiena_controls_hardfault_execution() {
    for ctrl in [1, 3] {
        let mut s = program(&[0xbf00]);
        load(&mut s, PC + 64, &[1, 0x24]);
        enable(&mut s, ctrl);
        s.step_one();
        assert_eq!(s.cpu().ipsr, 3);
        s.step_one();
        assert_eq!(
            s.halt_reason().is_some_and(|r| r.contains("lockup")),
            ctrl == 3
        );
        assert_eq!(s.cpu().r[4], (ctrl == 1) as u32);
    }
}

#[test]
fn unprivileged_return_and_denied_psp_or_msp_unstack() {
    for psp in [false, true] {
        for deny in [false, true] {
            let mut s = program(&[0xdf00, 0x6808]);
            s.cpu_mut().control = if psp { 3 } else { 1 };
            s.cpu_mut().sp_process = SP - 256;
            region(&mut s, 0, PC, RW);
            region(&mut s, 1, if psp { SP - 512 } else { SP - 256 }, RW);
            enable(&mut s, 5);
            s.step_one();
            assert_eq!(s.cpu().ipsr, 11);
            if deny {
                enable(&mut s, 1);
                s.cpu_write32(CTRL + 12, 0).unwrap();
            }
            s.step_one();
            if !deny {
                assert_eq!(s.cpu().ipsr, 0);
                assert_eq!(s.cpu().control & 1, 1);
                s.step_one();
                assert_eq!(s.cpu().ipsr, 3);
            } else if psp {
                assert_eq!(s.cpu().ipsr, 3);
            } else {
                assert_eq!(s.halt_reason(), Some("lockup: unstacking fault"));
            }
        }
    }
}

#[test]
fn tock_fault_handler_reads_reserved_v7_registers_as_zero() {
    for address in [
        0xe000_ed28,
        0xe000_ed2c,
        0xe000_ed34,
        0xe000_ed38,
        0xe000_ed3c,
    ] {
        let mut s = program(&[0x6808]);
        assert_eq!(s.peek(address, 4), Some(0));
        assert!(matches!(
            s.cpu_write32(address, 42),
            Err(essiun_core::bus::BusError::Unmapped { .. })
        ));
        s.cpu_mut().r[0] = 42;
        s.cpu_mut().r[1] = address;
        s.step_one();
        assert_eq!(s.cpu().r[0], 0, "{:?}", s.halt_reason());
        assert_eq!(s.cpu().pc, PC + 2);
    }
}

#[test]
fn denied_read_preserves_countflag() {
    let mut s = program(&[0xe7fe, 0x6808]);
    s.cpu_write32(0xe000_e014, 10).unwrap();
    s.cpu_write32(0xe000_e010, 5).unwrap();
    s.run_until(Tick(14));
    s.cpu_mut().pc = PC + 2;
    s.cpu_mut().r[1] = 0xe000_e010;
    s.cpu_mut().control = 1;
    assert_ne!(s.scs().systick.peek(16) & 65536, 0);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
    assert_ne!(s.scs().systick.peek(16) & 65536, 0);
}

#[test]
fn cached_second_halfword_can_be_revoked() {
    let mut s = program(&[]);
    load(&mut s, PC + 254, &[0, 0xf0, 0, 0xf8]);
    s.cpu_mut().pc = PC + 254;
    s.step_one();
    assert_eq!(s.cpu().pc, PC + 258);
    s.cpu_mut().pc = PC + 254;
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
}

#[test]
fn nmi_stacking_fault_during_hardfault_reports_lockup() {
    let mut s = program(&[0x6808]);
    load(&mut s, PC + 64, &0xbf00u16.to_le_bytes());
    region(&mut s, 0, PC, RW);
    enable(&mut s, 3);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
    s.cpu_write32(0xe000_ed04, 1 << 31).unwrap();
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("stacking fault"));
}

#[test]
fn debugger_control_write_enforces_alignment_before_privilege() {
    let mut s = program(&[0x6808]);
    s.cpu_mut().r[1] = CTRL + 1;
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    assert!(s.write_register(0, 22, 1));
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("Alignment"));
}

#[test]
fn default_map_forbids_peripheral_fetches() {
    for unprivileged in [false, true] {
        for pc in [0x4002_1000, 0x5000_0000, 0xc000_0058, 0xe000_e010] {
            let mut s = program(&[]);
            s.cpu_mut().pc = pc;
            s.cpu_mut().control = unprivileged as u8;
            s.run_until(Tick(1));
            assert_eq!(s.cpu().ipsr, 3, "{pc:#x} {unprivileged}");
            assert_eq!(s.peek(SP - 8, 4), Some(pc));
        }
    }
}

fn assert_frame_halt(s: &System, access: &str, address: u32, exception: u8) {
    assert!(s.is_halted());
    assert!(!s.halt_reason().unwrap().contains("lockup"));
    let reason = s.halt_reason().unwrap();
    for part in [
        format!("{access} fault"),
        format!("{address:#010x}"),
        format!("PC={:#010x}", s.cpu().pc),
        format!("exception={exception}"),
        "tick=".into(),
    ] {
        assert!(reason.contains(&part), "{reason}");
    }
}

#[test]
fn halt_before_stacking() {
    for (op, number) in [(0xdf00, 11), (0xbf00, 16)] {
        let mut s = program(&[op]);
        s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        if number == 16 {
            s.cpu_write32(0xe000_e100, 1).unwrap();
            s.cpu_write32(0xe000_e200, 1).unwrap();
        }
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        let mut batch = s.fork().unwrap();
        s.step_one();
        batch.run_until(Tick(50));
        assert_frame_halt(&s, "stacking", SP - 32, number);
        assert_eq!(s.cpu().sp_main, SP);
        assert_eq!(s.cpu().ipsr, 0);
        assert_eq!(s.scs().active_exception_count(), 0);
        if number == 16 {
            assert_eq!(s.scs().nvic.pending() & 1, 1);
        } else {
            assert_eq!(s.scs().scb.pending(), 1 << 11);
        }
        assert_eq!(s.halt_reason(), batch.halt_reason());
        assert!(s.save_state().unwrap() == batch.save_state().unwrap());
    }
}

#[test]
fn halt_before_unstacking() {
    for control in [0, 2] {
        let mut s = program(&[0xdf00]);
        s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        s.cpu_mut().control = control;
        s.cpu_mut().sp_process = SP - 256;
        s.step_one();
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        s.step_one();
        assert_frame_halt(
            &s,
            "unstacking",
            if control == 0 { SP - 32 } else { SP - 288 },
            11,
        );
        assert_eq!(s.cpu().pc, PC + 64);
        assert_eq!(s.cpu().ipsr, 11);
        assert_eq!(s.scs().active_exception_count(), 1);
    }
}

#[test]
fn halt_before_nmi_stacking_in_hardfault() {
    let mut s = program(&[0x6808]);
    load(&mut s, PC + 64, &0xbf00u16.to_le_bytes());
    region(&mut s, 0, PC, RW);
    enable(&mut s, 3);
    s.step_one();
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    s.cpu_write32(0xe000_ed04, 1 << 31).unwrap();
    s.step_one();
    assert_frame_halt(&s, "stacking", SP - 64, 2);
    assert_eq!(s.cpu().ipsr, 3);
    assert_eq!(s.cpu().sp_main, SP - 32);
    assert_eq!(s.scs().scb.pending(), 1 << 2);
}

#[test]
fn unprivileged_return_discards_forged_ipsr_without_mpu() {
    let mut s = program(&[0xdf00]);
    s.cpu_mut().control = 1;
    s.step_one();
    assert_eq!(s.cpu().ipsr, 11);
    s.cpu_write32(SP - 4, (1 << 24) | 15).unwrap();
    assert!(s.step_one());
    assert_eq!((s.cpu().ipsr, s.cpu().pc), (0, PC + 2));
}

#[test]
fn flash_alias_permissions_use_fetch_address() {
    for base in [0, 0x0800_0000] {
        let mut s = program(&[]);
        s.bus_mut().load_flash(0, &0x2007u16.to_le_bytes());
        region(&mut s, 0, base, RW);
        enable(&mut s, 1);
        s.cpu_mut().pc = base;
        s.step_one();
        assert_eq!(s.cpu().r[0], 7);
        s.cpu_mut().pc = base ^ 0x0800_0000;
        s.step_one();
        assert_eq!(s.cpu().ipsr, 3);
    }
}

#[test]
fn raw_access_ignores_regions() {
    let mut s = program(&[0x6808]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.cpu_write32(DATA, 42).unwrap();
    assert_eq!(s.cpu_read32(DATA), Ok(42));
    let mut bytes = [0; 4];
    assert_eq!(s.read_memory(DATA, &mut bytes), 4);
    assert_eq!(u32::from_le_bytes(bytes), 42);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
}

#[test]
fn observed_frame_faults_enter_hardfault() {
    use essiun_core::exec_observe::{ExecEvent, RecordingObserver};
    for tail in [false, true] {
        let mut s = program(&[0xdf00]);
        if tail {
            s.cpu_mut().control = 2;
            s.cpu_mut().sp_process = SP - 256;
            s.step_one();
            assert_eq!(s.cpu().ipsr, 11);
        }
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        let mut obs = RecordingObserver::default();
        s.step_one_observed(&mut obs);
        let expected = if tail { PC + 64 } else { PC + 2 };
        assert!(
            matches!(obs.events.as_slice(), [
            ExecEvent::Retired { .. },
            ExecEvent::ExceptionEntry { exception: 3, return_pc, handler_pc, .. }
        ] if *return_pc == expected && *handler_pc == PC + 64),
            "{:?}",
            obs.events
        );
    }
}

#[test]
fn rbar_valid_selects_region() {
    let mut s = program(&[0x6008, 0x680a]);
    assert_eq!(s.peek(CTRL - 4, 4), Some(0x800));
    s.cpu_write32(CTRL + 8, 0x2000_01e3).unwrap();
    s.cpu_mut().r[0] = 0x2000_02b5;
    s.cpu_mut().r[1] = CTRL + 8;
    s.run_until(Tick(2));
    assert_eq!(s.cpu().r[2], 0x2000_0205);
    assert_eq!(s.peek(CTRL + 4, 4), Some(5));
    s.cpu_write32(CTRL + 4, 0).unwrap();
    assert_eq!(s.peek(CTRL + 8, 4), Some(PC));
}

#[test]
fn dma_ignores_cpu_regions() {
    let mut s = program(&[0xe7fe]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    for (a, v) in [
        (DATA, 42),
        (0x4002_1038, 1),
        (0x4002_0010, DATA),
        (0x4002_0014, DATA + 4),
        (0x4002_000c, 1),
        (0x4002_0008, 1 | 1 << 14),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(4));
    assert_eq!(s.cpu_read32(DATA + 4), Ok(42));
}

#[test]
fn restored_unprivileged_ppb_access_is_denied() {
    let mut s = program(&[0x6808]);
    s.cpu_mut().control = 1;
    s.cpu_mut().r[1] = CTRL;
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    let mut restored = System::new(None);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    for mut x in [restored, s.fork().unwrap()] {
        x.run_until(Tick(2));
        let reason = x.halt_reason().unwrap();
        assert!(
            reason.contains("PrivilegeViolation") && reason.ends_with(" at 0xe000ed94"),
            "{reason}"
        );
    }
}

#[test]
fn invalid_hardfault_vector_locks_up() {
    for ctrl in [0, 5] {
        let mut s = program(&[0x6808]);
        s.cpu_write32(PC - 256 + 12, PC + 64).unwrap();
        s.cpu_mut().r[1] = 0x6000_0000;
        enable(&mut s, ctrl);
        s.step_one();
        assert_eq!(
            s.halt_reason(),
            Some("lockup: invalid exception vector Thumb state")
        );
    }
}
