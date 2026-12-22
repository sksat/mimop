use essiun_core::{
    board::{FaultPolicy, MmioPolicy},
    debug::DebugTarget,
    state::SaveState,
    time::Tick,
};
use essiun_rp2040::system::Rp2040System as System;

const PC: u32 = 0x2000_0100;
const DATA: u32 = 0x2000_0300;
const SP: u32 = 0x2004_0000;
const CTRL: u32 = 0xe000_ed94;
const RW: u32 = 0x0300_000f;

fn program(code: &[u16]) -> System {
    let mut s = System::new();
    s.bus.sram_mut().load(
        PC,
        &code
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    s.core0.cpu.pc = PC;
    s.core0.cpu.sp_main = SP;
    s.core0.cpu.r[1] = DATA;
    s.write_ppb(0, 0xe000_ed08, PC - 256);
    for n in [3, 11, 15, 16] {
        s.bus.sram_mut().write32(PC - 256 + n * 4, PC + 65);
    }
    s.bus.sram_mut().load(PC + 64, &[0x70, 0x47]);
    s
}

fn region(s: &mut System, n: u32, a: u32, attr: u32) {
    assert!(s.write_ppb(0, CTRL + 8, a | 16 | n));
    assert!(s.write_ppb(0, CTRL + 12, attr));
}

fn enable(s: &mut System, v: u32) {
    assert!(s.write_ppb(0, CTRL, v));
}

#[test]
fn cpu_mpu_registers_are_independent() {
    let mut s = program(&[0x6008, 0x680a, 0x684b]);
    s.launch_core1(PC | 1, SP - 256, PC - 256);
    for (i, c) in [&mut s.core0, &mut s.core1].into_iter().enumerate() {
        c.cpu.r[0] = i as u32 + 2;
        c.cpu.r[1] = CTRL + 4;
    }
    s.run_until(Tick(3));
    assert_eq!(s.core0.cpu.r[2], 2);
    assert_eq!(s.core1.cpu.r[2], 3);
    assert_eq!(s.core0.cpu.r[3], 2);
    assert_eq!(s.core1.cpu.r[3], 3);
    let mut b = [0; 4];
    assert_eq!(s.read_memory(CTRL - 4, &mut b), 4);
    assert_eq!(u32::from_le_bytes(b), 8 << 8);
}

#[test]
fn subword_mpu_access_is_unmapped() {
    for op in [0x7808, 0x8808, 0x7008, 0x8008] {
        let mut s = program(&[op]);
        s.core0.cpu.r[1] = CTRL;
        s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        s.step_one();
        assert!(s.halt_reason().unwrap().contains("Unmapped"));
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
                s.core0.cpu.control = user as u8;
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
        assert_eq!(s.core0.cpu.ipsr == 0, ok);
    }
}

#[test]
fn bl_second_halfword_outside_region() {
    let mut s = program(&[]);
    s.core0.cpu.pc = PC + 254;
    s.bus.sram_mut().load(PC + 254, &[0, 0xf0, 0, 0xf8]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    s.step_one();
    let r = s.halt_reason().unwrap();
    assert!(r.contains("20000200") && r.contains("200001fe"), "{r}");
}

#[test]
fn unprivileged_ppb_sio_and_special_registers() {
    for op in [0x6808, 0x6008] {
        let mut s = program(&[0xf380, 0x8814, op]);
        s.core0.cpu.r[0] = 1;
        s.core0.cpu.r[1] = CTRL + 4;
        s.run_until(Tick(2));
        assert_eq!(s.core0.cpu.ipsr, 3);
        assert_eq!(s.bus.sram().read32(SP - 8), Some(PC + 4));
        assert_eq!(s.core0.scs.read_mpu(CTRL + 4), Some(0));
    }
    let mut s = program(&[
        0xf380, 0x8814, 0xb672, 0xf3ef, 0x8208, 0xf383, 0x8814, 0x6808,
    ]);
    s.core0.cpu.r[0] = 1;
    s.core0.cpu.r[1] = 0xd000_0000;
    s.run_until(Tick(5));
    assert_eq!(s.core0.cpu.r[2], 0);
    assert!(!s.core0.cpu.primask);
    assert_eq!(s.core0.cpu.control, 1);
    assert_eq!(s.core0.cpu.ipsr, 0);
    s.core0.cpu.pc = PC + 14;
    region(&mut s, 0, PC, RW);
    enable(&mut s, 5);
    s.step_one();
    assert_eq!(s.core0.cpu.ipsr, 3);
}

#[test]
fn multiword_fault_restores_registers() {
    for op in [0xb403, 0xbc03, 0xc203, 0xca03, 0xca0c] {
        let mut s = program(&[op]);
        s.core0.cpu.r[2] = DATA - 4;
        s.core0.cpu.r[0] = 42;
        s.core0.cpu.sp_main = if op == 0xb403 { DATA + 4 } else { DATA - 4 };
        let before = s.core0.cpu.clone();
        region(&mut s, 0, DATA, 15);
        enable(&mut s, 5);
        s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
        s.step_one();
        assert!(s.is_halted());
        assert_eq!(s.core0.cpu.r, before.r);
        assert_eq!(s.core0.cpu.sp_main, before.sp_main);
    }
}

#[test]
fn unpredictable_configuration_stops_under_all_policies() {
    for (off, val, msg) in [
        (0, 2, "HFNMIENA"),
        (4, 8, "RNR"),
        (8, 24, "RBAR"),
        (12, 1, "SIZE"),
        (12, 0x400000f, "AP"),
    ] {
        for policy in [FaultPolicy::Deliver, FaultPolicy::HaltBeforeDelivery] {
            for mmio in [MmioPolicy::Strict, MmioPolicy::Lenient] {
                let mut s = program(&[0x6008]);
                enable(&mut s, 5);
                s.set_fault_policy(policy);
                s.set_mmio_policy(mmio);
                s.core0.cpu.r[1] = CTRL + off;
                s.core0.cpu.r[0] = val;
                s.step_one();
                let r = s.halt_reason().unwrap();
                for part in [msg, "core 0", "20000100", "tick"] {
                    assert!(r.contains(part), "{r}");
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
    assert_eq!(s.core0.cpu.r[0], 1);
    let mut s = program(&[0x3001, 0xe7fd]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    let mut f = s.fork().unwrap();
    let mut r = System::new();
    r.restore_state(&s.save_state().unwrap()).unwrap();
    for x in [&mut s, &mut f, &mut r] {
        x.run_until(Tick(50));
    }
    assert_eq!(s.save_state().unwrap(), f.save_state().unwrap());
    assert_eq!(s.save_state().unwrap(), r.save_state().unwrap());
    assert_eq!(s.core0.cpu.r[0], 25);
    s.reset();
    assert_eq!(s.core0.scs.read_mpu(CTRL), Some(0));
}

#[test]
fn denied_stack_on_svc_irq_and_fault_enters_hardfault() {
    for op in [0xdf00, 0xbf00, 0x6808] {
        let mut s = program(&[op]);
        if op == 0xbf00 {
            s.write_ppb(0, 0xe000_e100, 1);
            s.write_ppb(0, 0xe000_e200, 1);
        }
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        s.step_one();
        assert_eq!(s.core0.cpu.ipsr, 3);
        assert_eq!(s.core0.cpu.sp_main, SP - 32);
        assert_eq!(s.bus.sram().read32(SP - 4), Some(0));
    }
}

#[test]
fn hfnmiena_controls_hardfault_execution() {
    for ctrl in [1, 3] {
        let mut s = program(&[0xbf00]);
        s.bus.sram_mut().load(PC + 64, &[1, 0x24]);
        enable(&mut s, ctrl);
        s.step_one();
        assert_eq!(s.core0.cpu.ipsr, 3);
        s.step_one();
        assert_eq!(s.lockup_report().is_some(), ctrl == 3);
        assert_eq!(s.core0.cpu.r[4], (ctrl == 1) as u32);
    }
}

#[test]
fn unprivileged_return_and_denied_psp_or_msp_unstack() {
    for psp in [false, true] {
        for deny in [false, true] {
            let mut s = program(&[0xdf00, 0x6808]);
            s.core0.cpu.control = if psp { 3 } else { 1 };
            s.core0.cpu.sp_process = SP - 256;
            region(&mut s, 0, PC, RW);
            region(&mut s, 1, if psp { SP - 512 } else { SP - 256 }, RW);
            enable(&mut s, 5);
            s.step_one();
            assert_eq!(s.core0.cpu.ipsr, 11);
            s.core0.clear_event();
            if deny {
                enable(&mut s, 1);
                s.write_ppb(0, CTRL + 12, 0);
            }
            s.step_one();
            if !deny {
                assert_eq!(s.core0.cpu.ipsr, 0);
                assert_eq!(s.core0.cpu.control & 1, 1);
                s.step_one();
                assert_eq!(s.core0.cpu.ipsr, 3);
            } else if psp {
                assert_eq!(s.core0.cpu.ipsr, 3);
                assert!(s.core0.event_register());
            } else {
                assert!(s.lockup_report().is_some());
            }
        }
    }
}

#[test]
fn dma_ignores_cpu_regions() {
    use essiun_rp2040::bus::WriteKind;
    let mut s = program(&[0xe7fe]);
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.bus.sram_mut().write32(DATA, 42);
    for (a, v) in [(0, DATA), (4, DATA + 4), (8, 1), (12, 9 | (63 << 15))] {
        s.dma.write_reg(a, v, WriteKind::Normal);
    }
    s.run_until(Tick(20));
    assert_eq!(s.bus.sram().read32(DATA + 4), Some(42));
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
        s.core0.cpu.r[0] = 42;
        s.core0.cpu.r[1] = address;
        s.step_one();
        assert_eq!(s.core0.cpu.r[0], 0, "{:?}", s.halt_reason());
        assert_eq!(s.core0.cpu.pc, PC + 2);
    }
}

#[test]
fn denied_read_preserves_countflag() {
    let mut s = program(&[0xe7fe, 0x6808]);
    s.write_ppb(0, 0xe000_e014, 10);
    s.write_ppb(0, 0xe000_e010, 5);
    s.run_until(Tick(14));
    s.core0.cpu.pc = PC + 2;
    s.core0.cpu.r[1] = 0xe000_e010;
    s.core0.cpu.control = 1;
    s.refresh_protection();
    assert_ne!(s.core0.scs.systick.peek(16) & 65536, 0);
    s.step_one();
    assert_eq!(s.core0.cpu.ipsr, 3);
    assert_ne!(s.core0.scs.systick.peek(16) & 65536, 0);
}

#[test]
fn cached_second_halfword_can_be_revoked() {
    let mut s = program(&[]);
    s.bus.sram_mut().load(PC + 254, &[0, 0xf0, 0, 0xf8]);
    s.core0.cpu.pc = PC + 254;
    s.step_one();
    assert_eq!(s.core0.cpu.pc, PC + 258);
    s.core0.cpu.pc = PC + 254;
    region(&mut s, 0, PC, RW);
    enable(&mut s, 1);
    s.step_one();
    assert_eq!(s.core0.cpu.ipsr, 3);
}

#[test]
fn denied_fetch_never_pops_fifo_and_mpu_only_code_is_not_cached() {
    let mut s = program(&[]);
    s.periph.sio.fifo.drain_rx(0);
    s.periph.sio.write(1, 0x54, 0xbf00_bf00);
    s.core0.cpu.pc = 0xd000_0058;
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    enable(&mut s, 1);
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("AccessViolation"));
    assert_eq!(s.periph.sio.read(0, 0x50) & 1, 1);

    let mut s = program(&[]);
    s.periph.sio.fifo.drain_rx(0);
    region(&mut s, 0, 0xd000_0000, RW);
    enable(&mut s, 1);
    for value in [1, 2] {
        s.periph.sio.write(1, 0x54, 0x2000 | value);
        s.core0.cpu.pc = 0xd000_0058;
        s.step_one();
        assert_eq!(s.core0.cpu.r[0], value);
    }
}

#[test]
fn nmi_stacking_fault_during_hardfault_reports_lockup() {
    let mut s = program(&[0x6808]);
    s.bus.sram_mut().load(PC + 64, &0xbf00u16.to_le_bytes());
    region(&mut s, 0, PC, RW);
    enable(&mut s, 3);
    s.step_one();
    assert_eq!(s.core0.cpu.ipsr, 3);
    s.write_ppb(0, 0xe000_ed04, 1 << 31);
    s.step_one();
    assert!(s.lockup_report().unwrap().cause.contains("stacking fault"));
}

#[test]
fn debugger_control_write_enforces_alignment_before_privilege() {
    let mut s = program(&[0x6808]);
    s.core0.cpu.r[1] = CTRL + 1;
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    assert!(s.write_register(0, 22, 1));
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("Alignment"));
}

#[test]
fn protected_cpu1_retries_a_contended_store() {
    let mut s = program(&[0x6008, 0xe7fe]);
    s.launch_core1(PC | 1, SP - 256, PC - 256);
    s.core0.cpu.r[0] = 42;
    s.core1.cpu.r[0] = 43;
    s.core1.cpu.r[1] = DATA;
    assert!(s.write_ppb(1, CTRL, 5));
    s.step_one();
    assert_eq!(s.core1.cpu.pc, PC);
    assert_eq!(s.bus.sram().read32(DATA), Some(42));
    s.step_one();
    assert_eq!(s.core1.cpu.pc, PC + 2);
    assert_eq!(s.bus.sram().read32(DATA), Some(43));
}

#[test]
fn disabled_mpu_is_programmed_under_both_mmio_policies() {
    for mmio in [MmioPolicy::Strict, MmioPolicy::Lenient] {
        // The batched path reaches the registers only by replaying the instruction.
        let mut s = program(&[0x6008, 0x680a, 0xc903, 0xe7fe]);
        s.set_mmio_policy(mmio);
        s.core0.cpu.r[0] = 7;
        s.core0.cpu.r[1] = CTRL + 4;
        s.run_until(Tick(3));
        assert!(!s.is_halted(), "{:?}", s.halt_reason());
        assert_eq!(s.core0.scs.read_mpu(CTRL + 4), Some(7));
        assert_eq!(s.core0.cpu.r[2], 7);
        assert_eq!((s.core0.cpu.r[0], s.core0.cpu.r[1]), (7, 7));
        assert_eq!(s.core0.cpu.pc, PC + 6);

        for (off, val, msg) in [(0, 2, "HFNMIENA"), (4, 8, "RNR"), (8, 24, "RBAR")] {
            let mut s = program(&[0x6008]);
            s.set_mmio_policy(mmio);
            s.core0.cpu.r[0] = val;
            s.core0.cpu.r[1] = CTRL + off;
            s.run_until(Tick(4));
            let r = s.halt_reason().unwrap();
            assert!(r.contains(msg) && r.contains("20000100"), "{r}");
            assert_eq!(s.core0.cpu.pc, PC);
        }
    }
}

// DDI 0419E Table B3-1: Peripheral, Device and System are XN without an MPU too.
#[test]
fn default_map_forbids_peripheral_fetches() {
    for unprivileged in [false, true] {
        for pc in [0x4005_4000, 0x5010_0000, 0xd000_0058, 0xe000_e010] {
            let mut s = program(&[]);
            s.core0.cpu.pc = pc;
            s.core0.cpu.control = unprivileged as u8;
            s.refresh_protection();
            s.periph.sio.write(1, 0x54, 0xbf00_bf00);
            s.run_until(Tick(1));
            assert_eq!(s.core0.cpu.ipsr, 3, "{pc:#x} {unprivileged}");
            assert_eq!(s.bus.sram().read32(SP - 8), Some(pc));
            assert_eq!(s.periph.sio.read(0, 0x50) & 1, 1, "fetch popped the FIFO");
        }
    }
}

#[test]
fn mpu_loop_firmware_stays_unprivileged() {
    let Some(elf) = essiun_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "mpu_loop")
    else {
        return;
    };
    let mut s = System::new();
    s.load_elf(&elf).unwrap();
    s.run_until(Tick(2000));
    assert_eq!((s.core0.cpu.ipsr, s.core0.cpu.control), (0, 1));
    assert_eq!(s.core0.scs.read_mpu(CTRL), Some(5));
    assert_ne!(s.bus.sram().read32(0x2001_0000), Some(0));
    assert!(s.batched_ticks() > 1900);
}

fn assert_frame_halt(s: &System, access: &str, address: u32, exception: u8) {
    assert!(s.is_halted());
    assert!(s.lockup_report().is_none());
    let reason = s.halt_reason().unwrap();
    for part in [
        format!("{access} fault"),
        format!("{address:#010x}"),
        "core 0".into(),
        format!("PC={:#010x}", s.core0.cpu.pc),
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
            s.write_ppb(0, 0xe000_e100, 1);
            s.write_ppb(0, 0xe000_e200, 1);
        }
        region(&mut s, 0, PC, RW);
        enable(&mut s, 1);
        let mut batch = s.fork().unwrap();
        s.step_one();
        batch.run_until(Tick(50));
        assert_frame_halt(&s, "stacking", SP - 32, number);
        #[cfg(feature = "profile")]
        assert_eq!(s.profile.irq_entries, 0);
        assert_eq!(s.core0.cpu.sp_main, SP);
        assert_eq!(s.core0.cpu.ipsr, 0);
        assert_eq!(s.core0.scs.active_exception_count(), 0);
        if number == 16 {
            assert_eq!(s.core0.scs.nvic.pending() & 1, 1);
        } else {
            assert_eq!(s.core0.scs.scb.pending(), 1 << 11);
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
        s.core0.cpu.control = control;
        s.core0.cpu.sp_process = SP - 256;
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
        assert_eq!(s.core0.cpu.pc, PC + 64);
        assert_eq!(s.core0.cpu.ipsr, 11);
        assert_eq!(s.core0.scs.active_exception_count(), 1);
    }
}

#[test]
fn halt_before_nmi_stacking_in_hardfault() {
    let mut s = program(&[0x6808]);
    s.bus.sram_mut().load(PC + 64, &0xbf00u16.to_le_bytes());
    region(&mut s, 0, PC, RW);
    enable(&mut s, 3);
    s.step_one();
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    s.write_ppb(0, 0xe000_ed04, 1 << 31);
    s.step_one();
    assert_frame_halt(&s, "stacking", SP - 64, 2);
    assert_eq!(s.core0.cpu.ipsr, 3);
    assert_eq!(s.core0.cpu.sp_main, SP - 32);
    assert_eq!(s.core0.scs.scb.pending(), 1 << 2);
}

#[test]
fn restore_unprivileged_ppb_and_core1_mpu() {
    for (core, mpu) in [(0, false), (1, false), (1, true)] {
        let mut s = program(&[0x6808]);
        if core == 1 {
            s.core0.cpu.pc = PC + 16;
            s.bus.sram_mut().load(PC + 16, &0xe7feu16.to_le_bytes());
            s.launch_core1(PC | 1, SP - 256, PC - 256);
        }
        if mpu {
            s.core1.cpu.r[1] = DATA;
            s.write_ppb(1, CTRL + 8, DATA);
            s.write_ppb(1, CTRL + 12, 15);
            s.write_ppb(1, CTRL, 5);
        } else {
            assert!(s.write_register(core, 22, 1));
            if core == 0 {
                s.core0.cpu.r[1] = CTRL;
            } else {
                s.core1.cpu.r[1] = CTRL;
            }
        }
        let mut restored = System::new();
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        for mut x in [restored, s.fork().unwrap()] {
            x.step_one();
            let c = if core == 0 { &x.core0 } else { &x.core1 };
            assert_eq!(c.cpu.ipsr, 3, "core {core}, MPU {mpu}");
        }
    }
}

#[test]
fn restore_rejects_invalid_mpu() {
    use essiun_core::state::{StateCodec, StateError};
    let mut s = program(&[]);
    let base = 0x2345_6700u32;
    region(&mut s, 0, base, RW);
    s.write_ppb(0, CTRL + 4, 7);
    enable(&mut s, 5);
    let bytes = s.save_state_with(StateCodec::Postcard).unwrap();
    let marker = postcard::to_allocvec(&(5u32, 7u32, base, RW)).unwrap();
    let mut offsets = bytes
        .windows(marker.len())
        .enumerate()
        .filter(|(_, w)| *w == marker);
    let start = offsets.next().unwrap().0;
    assert!(offsets.next().is_none());
    // Keep the encoded length fixed so only MPU validation can reject the bank.
    for (rnr, attr) in [(8u32, RW), (7, RW | 1 << 6)] {
        let mut corrupt = bytes.clone();
        let replacement = postcard::to_allocvec(&(5u32, rnr, base, attr)).unwrap();
        corrupt[start..start + marker.len()].copy_from_slice(&replacement);
        let (body, crc) = corrupt.split_at_mut(bytes.len() - 4);
        crc.copy_from_slice(&crc32fast::hash(body).to_le_bytes());
        assert!(matches!(
            System::new().restore_state(&corrupt),
            Err(StateError::InvalidState(_))
        ));
    }
}
