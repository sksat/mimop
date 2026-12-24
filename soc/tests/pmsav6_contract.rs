use super::*;

pub(super) const PC: u32 = 0x2000_0100;
pub(super) const DATA: u32 = 0x2000_0300;
pub(super) const CTRL: u32 = 0xe000_ed94;
pub(super) const RW: u32 = 0x0300_000f;

fn load(s: &mut System, a: u32, bytes: &[u8]) {
    assert_eq!(s.write_memory(a, bytes), bytes.len());
}

pub(super) fn program(code: &[u16]) -> System {
    let mut s = new_system();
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
    write_ppb(&mut s, 0xe000_ed08, PC - 256);
    for n in [3, 11, 15, 16] {
        load(&mut s, PC - 256 + n * 4, &(PC + 65).to_le_bytes());
    }
    load(&mut s, PC + 64, &[0x70, 0x47]);
    s
}

pub(super) fn region(s: &mut System, n: u32, a: u32, attr: u32) {
    write_ppb(s, CTRL + 8, a | 16 | n);
    write_ppb(s, CTRL + 12, attr);
}

pub(super) fn enable(s: &mut System, v: u32) {
    write_ppb(s, CTRL, v);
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
    assert!(r.contains("0x20000200"), "{r}");
    assert_eq!(s.cpu().pc, PC + 254);
    assert_fetch_context(r);
}

#[test]
fn unprivileged_ppb_and_special_registers() {
    check_unprivileged(DATA);
}

pub(super) fn check_unprivileged(address: u32) {
    for op in [0x6808, 0x6008] {
        let mut s = program(&[0xf380, 0x8814, op]);
        s.cpu_mut().r[0] = 1;
        s.cpu_mut().r[1] = CTRL + 4;
        s.run_until(Tick(2));
        assert_eq!(s.cpu().ipsr, 3);
        assert_eq!(peek32(&s, SP - 8), Some(PC + 4));
        assert_eq!(peek32(&s, CTRL + 4), Some(0));
    }
    let mut s = program(&[
        0xf380, 0x8814, 0xb672, 0xf3ef, 0x8208, 0xf383, 0x8814, 0x6808,
    ]);
    s.cpu_mut().r[0] = 1;
    s.cpu_mut().r[1] = address;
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
                        assert_invalid_write(&mut s, CTRL + off, val);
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
                        for part in [msg, HALT_CONTEXT] {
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
    for &step_first in STEP_BEFORE_FORK {
        let mut s = program(&[0x3001, 0xe7fd]);
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        if step_first {
            s.step_one();
        }
        let mut f = s.fork().unwrap();
        let mut r = new_system();
        r.restore_state(&s.save_state().unwrap()).unwrap();
        for x in [&mut s, &mut f, &mut r] {
            x.run_until(Tick(50));
        }
        assert_eq!(s.save_state().unwrap(), f.save_state().unwrap());
        assert_eq!(s.save_state().unwrap(), r.save_state().unwrap());
        assert_eq!(s.cpu().r[0], 25);
        reset(&mut s);
        assert_eq!(peek32(&s, CTRL), Some(0));
    }
}

#[test]
fn denied_stack_on_svc_irq_and_fault_enters_hardfault() {
    for op in [0xdf00, 0xbf00, 0x6808] {
        let mut s = program(&[op]);
        if op == 0xbf00 {
            write_ppb(&mut s, 0xe000_e100, 1);
            write_ppb(&mut s, 0xe000_e200, 1);
        }
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        s.step_one();
        assert_eq!(s.cpu().ipsr, 3);
        assert_eq!(s.cpu().sp_main, SP - 32);
        assert_eq!(peek32(&s, SP - 4), Some(0));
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
        assert_eq!(lockup(&s).is_some(), ctrl == 3);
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
            clear_event(&mut s);
            if deny {
                enable(&mut s, 1);
                write_ppb(&mut s, CTRL + 12, 0);
            }
            s.step_one();
            if !deny {
                assert_eq!(s.cpu().ipsr, 0);
                assert_eq!(s.cpu().control & 1, 1);
                s.step_one();
                assert_eq!(s.cpu().ipsr, 3);
            } else if psp {
                assert_event(&s);
                assert_eq!(s.cpu().ipsr, 3);
            } else {
                assert_unstack_lockup(&s);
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
        assert_eq!(peek32(&s, address), Some(0));
        assert_reserved_write(&mut s, address);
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
    write_ppb(&mut s, 0xe000_e014, 10);
    write_ppb(&mut s, 0xe000_e010, 5);
    s.run_until(Tick(14));
    s.cpu_mut().pc = PC + 2;
    s.cpu_mut().r[1] = 0xe000_e010;
    assert!(s.write_register(0, 22, 1));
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
    write_ppb(&mut s, 0xe000_ed04, 1 << 31);
    s.step_one();
    assert!(lockup(&s).unwrap().contains("stacking fault"));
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

fn assert_frame_halt(s: &System, access: &str, address: u32, exception: u8) {
    assert!(s.is_halted());
    assert_frame_context(s);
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
            write_ppb(&mut s, 0xe000_e100, 1);
            write_ppb(&mut s, 0xe000_e200, 1);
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
    write_ppb(&mut s, 0xe000_ed04, 1 << 31);
    s.step_one();
    assert_frame_halt(&s, "stacking", SP - 64, 2);
    assert_eq!(s.cpu().ipsr, 3);
    assert_eq!(s.cpu().sp_main, SP - 32);
    assert_eq!(s.scs().scb.pending(), 1 << 2);
}

#[test]
fn unprivileged_return_discards_forged_ipsr_without_mpu() {
    let mut s = program(&[0xdf00]);
    assert!(s.write_register(0, 22, 1));
    s.step_one();
    assert_eq!(s.cpu().ipsr, 11);
    load(&mut s, SP - 4, &((1u32 << 24) | 15).to_le_bytes());
    assert_step(&mut s);
    assert_eq!((s.cpu().ipsr, s.cpu().pc), (0, PC + 2));
}

#[test]
fn rbar_valid_selects_region() {
    let mut s = program(&[0x6008, 0x680a]);
    assert_eq!(peek32(&s, CTRL - 4), Some(0x800));
    write_ppb(&mut s, CTRL + 8, 0x2000_01e3);
    s.cpu_mut().r[0] = 0x2000_02b5;
    s.cpu_mut().r[1] = CTRL + 8;
    s.run_until(Tick(2));
    assert_eq!(s.cpu().r[2], 0x2000_0205);
    assert_eq!(peek32(&s, CTRL + 4), Some(5));
    write_ppb(&mut s, CTRL + 4, 0);
    assert_eq!(peek32(&s, CTRL + 8), Some(PC));
}

pub(super) fn check_subword_access(reason: &str) {
    for op in [0x7808, 0x8808, 0x7008, 0x8008] {
        let mut s = program(&[op]);
        s.cpu_mut().r[1] = CTRL;
        s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        s.step_one();
        assert!(s.halt_reason().unwrap().contains(reason));
    }
}

// DDI 0419E Table B3-1: Peripheral, Device and System are XN without an MPU too.
#[test]
fn default_map_forbids_peripheral_fetches() {
    for unprivileged in [false, true] {
        for pc in [
            0x4005_4000,
            0x5010_0000,
            0xd000_0058,
            0x4002_1000,
            0x5000_0000,
            0xc000_0058,
            0xe000_e010,
        ] {
            let mut s = program(&[]);
            s.cpu_mut().pc = pc;
            assert!(s.write_register(0, 22, unprivileged as u32));
            run_peripheral_fetch(&mut s);
            assert_eq!(s.cpu().ipsr, 3, "{pc:#x} {unprivileged}");
            assert_eq!(peek32(&s, SP - 8), Some(pc));
        }
    }
}
