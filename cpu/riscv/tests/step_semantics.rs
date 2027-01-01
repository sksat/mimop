mod support;
use mimop_riscv::DecodeCache;
use mimop_riscv::hazard3::{Hart, Hazard3Config, StepOutcome};

#[test]
fn trapping_instruction_retirement() {
    for (word, width, cause, retired) in [
        (0x0000_0073u32, 4, 11, 1),
        (0x0010_0073, 4, 3, 1),
        (0x9002, 2, 3, 1),
        (0x0000, 2, 2, 0),
    ] {
        let mut h = Hart::new(Hazard3Config::default());
        h.csr_write_debug(0x320, 0);
        let mut b = Ram::new();
        b.load(0, &word.to_le_bytes()[..width]);
        assert_eq!(run(&mut h, &mut b), StepOutcome::Trap { mcause: cause });
        assert_eq!(h.csr_read_debug(0xb02), Some(retired), "{word:#x}");
    }
}

#[test]
fn mret_retirement() {
    let mut h = Hart::new(Hazard3Config::default());
    h.csr_write_debug(0x320, 0);
    h.csr_write_debug(0x341, 0x40);
    let mut b = Ram::new();
    b.load(0, &0x3020_0073u32.to_le_bytes());
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(h.pc(), 0x40);
    assert_eq!(h.csr_read_debug(0xb02), Some(1));
}

#[test]
fn high_counter_writes_allow_low_counter_increment() {
    for (csr, low, high) in [(0xb80u32, 0xb00, 0xb80), (0xb82, 0xb02, 0xb82)] {
        let mut h = Hart::new(Hazard3Config::default());
        h.csr_write_debug(0x320, 0);
        h.csr_write_debug(low as u16, 7);
        h.set_reg(10, 9);
        let mut b = Ram::new();
        let word = (csr << 20) | (10 << 15) | (1 << 12) | (11 << 7) | 0x73;
        b.load(0, &word.to_le_bytes());
        assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
        assert_eq!(h.csr_read_debug(high as u16), Some(9));
        assert_eq!(h.csr_read_debug(low as u16), Some(8));
    }
}
use support::Ram;
fn run(h: &mut Hart, b: &mut Ram) -> StepOutcome {
    h.step(b, &(), &mut DecodeCache::new())
}
fn code(b: &mut Ram, a: u32, w: u32) {
    b.load(a, &w.to_le_bytes())
}
#[test]
fn interrupt_priority_and_vector() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    h.csr_write_debug(0x305, 0x101);
    h.csr_write_debug(0x304, 0x888);
    h.csr_write_debug(0x300, 8);
    h.set_soft_irq(true);
    h.set_timer_irq(true);
    h.set_irq(0, true);
    h.csr_write_debug(0xbe0, 1 << 16);
    assert_eq!(
        run(&mut h, &mut b),
        StepOutcome::Trap { mcause: 0x8000000b }
    );
    assert_eq!(h.pc(), 0x12c);
    assert_eq!(h.csr_read_debug(0x341), Some(0));
    assert_eq!(h.csr_read_debug(0x300).unwrap() & 0x88, 0x80);
}
#[test]
fn wfi_wakes_without_global_mie() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    code(&mut b, 0, 0x10500073);
    code(&mut b, 4, 0x00100513);
    h.csr_write_debug(0x304, 8);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Sleeping);
    h.set_soft_irq(true);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(h.reg(10), 1);
}
#[test]
fn amo_retry_does_not_commit() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    code(&mut b, 0, 0x005525af);
    b.load(0x100, &4u32.to_le_bytes());
    h.set_reg(10, 0x100);
    h.set_reg(5, 3);
    b.exclusive_write_ok = false;
    assert_eq!(run(&mut h, &mut b), StepOutcome::AmoRetry);
    assert_eq!(h.pc(), 0);
    assert_eq!(h.reg(11), 0);
    assert_eq!(b.word(0x100), 4);
    b.exclusive_write_ok = true;
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(b.word(0x100), 7);
    assert_eq!(h.reg(11), 4);
}
#[test]
fn refused_amo_read_is_store_fault() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    code(&mut b, 0, 0x005525af);
    b.load(0x100, &4u32.to_le_bytes());
    h.set_reg(10, 0x100);
    b.exclusive_read_ok = false;
    assert_eq!(run(&mut h, &mut b), StepOutcome::Trap { mcause: 7 });
}
#[test]
fn second_halfword_fetch_fault_uses_start_pc() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    b.load(0, &[0x13, 0x05]);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Trap { mcause: 1 });
    assert_eq!(h.csr_read_debug(0x341), Some(0));
}
#[test]
fn counter_write_suppresses_increment() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    h.csr_write_debug(0x320, 0);
    h.csr_write_debug(0xb00, u32::MAX);
    code(&mut b, 0, 0xb000d073); // csrrwi x0,mcycle,1
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(h.csr_read_debug(0xb00), Some(1));
    assert_eq!(h.csr_read_debug(0xb80), Some(1));
    assert_eq!(h.csr_read_debug(0xb02), Some(1));
}

#[test]
fn reservation_survives_trap_entry() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    code(&mut b, 0, 0x100525af); // lr.w x11,(x10)
    code(&mut b, 4, 0x00000073); // ecall
    code(&mut b, 8, 0x185525af); // sc.w x11,x5,(x10)
    b.load(0x200, &7u32.to_le_bytes());
    h.set_reg(10, 0x200);
    h.set_reg(5, 9);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Trap { mcause: 11 });
    h.set_pc(8);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(h.reg(11), 0);
    assert_eq!(b.word(0x200), 9);
}

#[test]
fn mret_clears_reservation() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    code(&mut b, 0, 0x100525af);
    code(&mut b, 4, 0x30200073);
    code(&mut b, 8, 0x185525af);
    b.load(0x200, &7u32.to_le_bytes());
    h.set_reg(10, 0x200);
    h.set_reg(5, 9);
    h.csr_write_debug(0x341, 8);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(h.reg(11), 1);
    assert_eq!(b.word(0x200), 7);
}

#[test]
fn sc_with_valid_local_monitor_uses_global_address_check() {
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    code(&mut b, 0, 0x100525af);
    code(&mut b, 4, 0x1855a5af); // sc.w x11,x5,(x11)
    b.load(0x200, &7u32.to_le_bytes());
    b.load(0x204, &8u32.to_le_bytes());
    h.set_reg(10, 0x200);
    h.set_reg(11, 0x204);
    h.set_reg(5, 9);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    h.set_reg(11, 0x204);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(h.reg(11), 0);
    assert_eq!(b.word(0x204), 9);
}

#[test]
fn sc_outside_reserved_granule_fails() {
    // RP2350 global exclusive monitor: a 16-byte reservation granule
    // (datasheet 2.1.6). A plain RAM bus has no monitor of its own.
    let mut h = Hart::new(Hazard3Config::default());
    let mut b = Ram::new();
    code(&mut b, 0, 0x100525af);
    code(&mut b, 4, 0x1855a5af); // sc.w x11,x5,(x11)
    b.load(0x200, &7u32.to_le_bytes());
    b.load(0x210, &8u32.to_le_bytes());
    h.set_reg(10, 0x200);
    h.set_reg(5, 9);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    h.set_reg(11, 0x210);
    assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
    assert_eq!(h.reg(11), 1);
    assert_eq!(b.word(0x210), 8);
}

#[test]
fn failed_lr_and_amo_clear_local_monitor() {
    for faulting in [0x100525af, 0x005525af] {
        let mut h = Hart::new(Hazard3Config::default());
        let mut b = Ram::new();
        code(&mut b, 0, 0x100525af);
        code(&mut b, 4, faulting);
        code(&mut b, 8, 0x185525af);
        b.load(0x200, &7u32.to_le_bytes());
        h.set_reg(10, 0x200);
        h.set_reg(5, 9);
        assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
        h.set_reg(10, 0x201);
        assert!(matches!(run(&mut h, &mut b), StepOutcome::Trap { .. }));
        h.set_reg(10, 0x200);
        h.set_pc(8);
        assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
        assert_eq!(h.reg(11), 1);
    }
}

#[test]
fn sc_bus_fault_precedes_local_monitor_check() {
    for had_lr in [false, true] {
        let mut h = Hart::new(Hazard3Config::default());
        let mut b = Ram::new();
        code(&mut b, 0, 0x100525af);
        code(&mut b, 4, 0x1855a5af); // sc.w x11,x5,(x11)
        b.load(0x200, &7u32.to_le_bytes());
        h.set_reg(10, 0x200);
        h.set_reg(5, 9);
        if had_lr {
            assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
        }
        h.set_reg(11, 0x300); // unmapped global-monitor address
        b.exclusive_write_fault = true;
        h.set_pc(4);
        assert_eq!(run(&mut h, &mut b), StepOutcome::Trap { mcause: 7 });
    }
}

#[test]
fn faulting_lr_and_refused_amo_clear_monitor() {
    for faulting in [0x100525af, 0x005525af] {
        let mut h = Hart::new(Hazard3Config::default());
        let mut b = Ram::new();
        code(&mut b, 0, 0x100525af);
        code(&mut b, 4, faulting);
        code(&mut b, 8, 0x185525af);
        b.load(0x200, &7u32.to_le_bytes());
        h.set_reg(10, 0x200);
        h.set_reg(5, 9);
        assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
        h.set_reg(10, 0x300);
        if faulting != 0x100525af {
            b.exclusive_read_ok = false;
        }
        assert!(matches!(run(&mut h, &mut b), StepOutcome::Trap { .. }));
        h.set_reg(10, 0x200);
        h.set_pc(8);
        assert_eq!(run(&mut h, &mut b), StepOutcome::Retired);
        assert_eq!(h.reg(11), 1);
    }
}

// RP2350 datasheet D.6.3, E7. Every listed stepping is affected.
#[test]
fn user_mie_and_quiet_entry() {
    use mimop_riscv::hazard3::Priv;
    for affected in [true, false] {
        let mut h = Hart::new(Hazard3Config {
            user_requires_mie: affected,
            ..Default::default()
        });
        let mut b = Ram::new();
        code(&mut b, 0x8000, 0x00100513);
        h.set_pc(0x8000);
        h.csr_write_debug(0x3b0, 0x2003);
        h.csr_write_debug(0x3a0, 0x1f);
        h.csr_write_debug(0x304, 8);
        h.set_privilege(Priv::User);
        h.set_soft_irq(true);
        let mut batch = h.clone();
        let (count, _) = batch.run_quiet(&mut b, &mut DecodeCache::new(), 1, |_, _, _, _, _| None);
        assert_eq!(count, u64::from(affected));
        if count == 0 {
            run(&mut batch, &mut b);
        }
        assert_eq!(
            run(&mut h, &mut b),
            if affected {
                StepOutcome::Retired
            } else {
                StepOutcome::Trap { mcause: 0x80000003 }
            }
        );
        assert_eq!(h.pc(), batch.pc());
        assert_eq!(h.reg(10), batch.reg(10));
    }
}

// RP2350 D.6.4. Only the CSR write survives a Trigger Unit breakpoint.
#[test]
fn breakpoint_csr_write() {
    let mut h = Hart::new(Hazard3Config::default());
    h.set_reg(10, 7);
    h.set_reg(11, 42);
    h.breakpoint_csr_write(0x340515f3);
    assert_eq!(h.csr_read_debug(0x340), Some(7));
    assert_eq!(h.reg(11), 42);
    assert_eq!(h.pc(), 0);
}

// RP2350 D.6.5. Only cm.popret with multiple registers and a final bus fault.
#[test]
fn e31_unrecoverable_return() {
    for on in [false, true] {
        for (op, fault, affected) in [
            (0xbe52, 0x10c, true),
            (0xbe52, 0x108, false),
            (0xbe42, 0x10c, false),
            (0xbc52, 0x10c, false),
        ] {
            let mut h = Hart::new(Hazard3Config {
                popret_final_fault: on,
                ..Default::default()
            });
            let mut b = Ram::new();
            h.set_reg(2, 0x100);
            h.set_pc(0x40);
            code(&mut b, 0x40, op);
            code(&mut b, 0x108, 1);
            code(&mut b, 0x10c, 2);
            b.fault_read32 = Some(fault);
            if on && affected {
                assert_eq!(run(&mut h, &mut b), StepOutcome::UnrecoverablePopret);
                assert_eq!(h.pc(), 0x40);
            } else {
                assert_eq!(run(&mut h, &mut b), StepOutcome::Trap { mcause: 5 });
                assert_eq!(h.csr_read_debug(0x341), Some(0x40));
            }
        }
    }
}
