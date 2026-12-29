use super::{FLASH_END, PC, program};
use mimop_core::{
    debug::{DebugTarget, StopReason::*},
    state::SaveState,
    time::Tick,
};
#[test]
fn step_and_resume_at_breakpoints() {
    let mut s = program(&[0x3001, 0xe7fd]);
    assert_eq!(s.core_count(), 1);
    s.halt(1);
    assert!(!DebugTarget::is_halted(&s, 0));
    assert!(matches!(s.single_step(1), Error(_)));
    assert_eq!(s.read_register(1, 0), None);
    assert!(!s.write_register(1, 0, 42));
    let id = s.set_breakpoint(PC).unwrap();
    assert!(s.set_breakpoint(PC).is_none());
    assert!(s.set_breakpoint(u32::MAX).is_none());
    s.halt(0);
    assert_eq!(s.run_until_stop(Tick(5)), HaltRequest);
    assert_eq!(s.current_tick(), Tick(0));
    assert_eq!(s.single_step(0), SingleStep);
    assert_eq!(
        (
            s.read_register(0, 15).unwrap(),
            s.current_tick(),
            s.executed_instructions()
        ),
        (PC + 2, Tick(1), 1)
    );
    assert!(DebugTarget::is_halted(&s, 0));
    s.resume(0);
    assert_eq!(s.run_until_stop(Tick(2)), Breakpoint(PC));
    assert!(DebugTarget::is_halted(&s, 0));
    s.resume(0);
    assert_eq!(s.run_until_stop(Tick(10)), Breakpoint(PC));
    assert_eq!(s.cpu().r[0], 2);
    DebugTarget::reset(&mut s);
    assert!(DebugTarget::is_halted(&s, 0));
    assert_eq!(s.current_tick(), Tick(4));
    assert!(s.clear_breakpoint(id));
    assert!(!s.clear_breakpoint(id));
}

#[test]
fn continue_matches_batched_execution() {
    for bp in [false, true] {
        let mut s = program(&[0x3001, 0xe7fd]);
        let mut reference = s.fork().unwrap();
        if bp {
            s.set_breakpoint(PC + 12).unwrap();
        }
        reference.run_until(Tick(1000));
        assert_eq!(s.run_until_stop(Tick(1000)), HaltRequest);
        assert_eq!(s.current_tick(), reference.current_tick());
        assert_eq!(s.executed_instructions(), reference.executed_instructions());
        assert_eq!(s.cpu().r, reference.cpu().r);
        assert!(s.save_state().unwrap() == reference.save_state().unwrap());
    }
}
#[test]
fn patch_executed_flash_and_sram() {
    let mut s = program(&[0x2001, 0xe7fd]);
    for addr in [PC, 0x20000000] {
        for n in [1, 2] {
            assert_eq!(s.write_memory(addr, &[n, 0x20]), 2);
            let mut buf = [0; 2];
            assert_eq!(s.read_memory(addr, &mut buf), 2);
            assert_eq!(buf, [n, 0x20]);
            assert!(s.write_register(0, 15, addr));
            assert_eq!(s.single_step(0), SingleStep);
            assert_eq!(s.cpu().r[0], n as u32);
        }
    }
    assert_eq!(s.read_memory(u32::MAX, &mut [0; 2]), 0);
}
#[test]
fn debug_entry_completes_wfi_and_wfe() {
    for op in [0xbf30, 0xbf20] {
        let mut s = program(&[op, op, 0x2003]);
        s.run_until(Tick(3));
        assert!(s.is_sleeping());
        s.halt(0);
        assert!(!s.is_sleeping());
        assert_eq!(s.single_step(0), SingleStep);
        assert!(!s.is_sleeping());
        assert_eq!(s.read_register(0, 15).unwrap(), PC + 4);
    }
}
#[test]
fn machine_halt_is_an_error() {
    let mut s = program(&[0x6808]); // ldr r0, [r1]
    s.cpu_mut().r[1] = 0x6000_0000;
    s.set_fault_policy(mimop_core::board::FaultPolicy::HaltBeforeDelivery);
    assert!(matches!(s.run_until_stop(Tick(10)), Error(_)));
    assert_eq!(s.single_step(0), Error(s.halt_reason().unwrap().into()));
}

#[test]
fn debugger_session_survives_restore_but_is_not_forked() {
    let mut s = program(&[0x3001, 0xe7fd]);
    let bytes = s.save_state().unwrap();
    let id = s.set_breakpoint(PC).unwrap();
    s.halt(0);
    assert!(bytes == s.save_state().unwrap());
    let mut fork = s.fork().unwrap();
    assert_eq!(fork.run_until_stop(Tick(2)), HaltRequest);
    assert_eq!(fork.executed_instructions(), 2);
    s.restore_state(&bytes).unwrap();
    assert!(DebugTarget::is_halted(&s, 0));
    assert!(s.clear_breakpoint(id));
}

#[test]
fn partial_access_at_flash_end() {
    let mut s = program(&[0xbf00]);
    let addr = FLASH_END;
    assert_eq!(s.write_memory(addr, &[42, 43]), 1);
    let mut bytes = [0; 2];
    assert_eq!(s.read_memory(addr, &mut bytes), 1);
    assert_eq!(bytes, [42, 0]);
}

const HANDLER: u32 = 0x08000400;
fn install_handler(s: &mut impl DebugTarget) {
    for vector in [14, 15, 16] {
        assert_eq!(
            s.write_memory(0x08000000 + 4 * vector, &(HANDLER | 1).to_le_bytes()),
            4
        );
    }
    assert_eq!(s.write_memory(HANDLER, &[0, 0xbf, 0x70, 0x47]), 4);
}

#[test]
fn primask_defers_external_irq() {
    let mut s = program(&[0xbf00, 0xe7fe]);
    install_handler(&mut s);
    s.halt(0);
    assert!(s.write_register(0, mimop_core::debug::arm_reg::PRIMASK, 1));
    for a in [0xe000e100, 0xe000e200] {
        assert_eq!(s.write_memory(a, &1u32.to_le_bytes()), 4);
    }
    assert_eq!(s.single_step(0), SingleStep);
    assert_eq!(s.read_register(0, 15), Some(PC + 2));
    assert!(s.write_register(0, mimop_core::debug::arm_reg::PRIMASK, 0));
    assert_eq!(s.single_step(0), SingleStep);
    assert_eq!(s.read_register(0, 15), Some(HANDLER));
}

#[test]
fn breakpoint_at_exception_entry() {
    let mut s = program(&[0x3001, 0xe7fd]);
    install_handler(&mut s);
    s.set_breakpoint(HANDLER).unwrap();
    assert_eq!(s.write_memory(0xe000ed04, &(1u32 << 28).to_le_bytes()), 4);
    assert_eq!(s.run_until_stop(Tick(100)), Breakpoint(HANDLER));
}
#[test]
fn step_pending_exception() {
    for masked in [false, true] {
        let mut s = program(&[0x3001, 0xe7fd]);
        install_handler(&mut s);
        s.halt(0);
        assert!(s.write_register(0, mimop_core::debug::arm_reg::PRIMASK, masked as u32));
        assert_eq!(s.write_memory(0xe000ed04, &(1u32 << 28).to_le_bytes()), 4);
        assert_eq!(s.single_step(0), SingleStep);
        assert_eq!(
            s.read_register(0, 15),
            Some(if masked { PC + 2 } else { HANDLER })
        );
        if !masked {
            assert_eq!(s.single_step(0), SingleStep);
            assert_eq!(s.read_register(0, 15), Some(HANDLER + 2));
        }
    }
}
#[test]
fn systick_matches_batched_execution() {
    let mut s = program(&[0x3001, 0xe7fd]);
    install_handler(&mut s);
    assert_eq!(s.write_memory(HANDLER, &[1, 0x34]), 2);
    for (a, v) in [(0xe000e014, 31u32), (0xe000e018, 0), (0xe000e010, 7)] {
        assert_eq!(s.write_memory(a, &v.to_le_bytes()), 4);
    }
    let mut reference = s.fork().unwrap();
    s.set_breakpoint(HANDLER + 8).unwrap();
    reference.run_until(Tick(1000));
    assert_eq!(s.run_until_stop(Tick(1000)), HaltRequest);
    assert!(s.cpu().r[4] > 1);
    assert_eq!(s.current_tick(), reference.current_tick());
    assert_eq!(s.cpu().r, reference.cpu().r);
    assert!(s.save_state().unwrap() == reference.save_state().unwrap());
}
#[test]
fn probe_preserves_countflag() {
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(0xe000e014, 7).unwrap();
    s.cpu_write32(0xe000e018, 0).unwrap();
    s.cpu_write32(0xe000e010, 5).unwrap();
    s.run_until(Tick(50));
    for _ in 0..2 {
        let mut b = [0; 4];
        assert_eq!(s.read_memory_mut(0xe000e010, &mut b), 4);
        assert_ne!(u32::from_le_bytes(b) & (1 << 16), 0);
    }
}
#[test]
fn step_into_vector_at_current_pc() {
    let mut s = program(&[0xe7fe]);
    assert_eq!(
        s.write_memory(0x08000000 + 4 * 14, &(PC | 1).to_le_bytes()),
        4
    );
    s.halt(0);
    let sp = s.read_register(0, mimop_core::debug::arm_reg::SP).unwrap();
    assert_eq!(s.write_memory(0xe000ed04, &(1u32 << 28).to_le_bytes()), 4);
    assert_eq!(s.single_step(0), SingleStep);
    assert_eq!(s.read_register(0, 15), Some(PC));
    assert_eq!(
        s.read_register(0, mimop_core::debug::arm_reg::SP),
        Some(sp - 32)
    );
    assert_eq!(
        s.read_register(0, mimop_core::debug::arm_reg::XPSR)
            .unwrap()
            & 0x1ff,
        14
    );
    assert_eq!(s.executed_instructions(), 0);
}

#[test]
fn firmware_bkpt_is_resumable() {
    for comparator in [false, true] {
        let mut s = program(&[0x2007, 0xbe42, 0x3001, 0xbeab]);
        if comparator {
            s.set_breakpoint(PC + 8).unwrap();
        }
        assert_eq!(s.run_until_stop(Tick(100)), Breakpoint(PC + 2));
        assert!(DebugTarget::is_halted(&s, 0));
        assert_eq!(s.read_register(0, 15), Some(PC + 2));
        assert_eq!(s.single_step(0), Breakpoint(PC + 2));
        assert_eq!((s.executed_instructions(), s.current_tick()), (1, Tick(1)));
        assert!(s.write_register(0, 15, PC + 4));
        s.resume(0);
        assert_eq!(s.run_until_stop(Tick(100)), Breakpoint(PC + 6));
        assert_eq!(s.read_register(0, 0), Some(8));
        assert_eq!((s.executed_instructions(), s.current_tick()), (2, Tick(2)));
    }
}

#[test]
fn firmware_bkpt_preserves_pending_exception() {
    use mimop_core::debug::arm_reg::{PRIMASK, XPSR};
    const ICSR: u32 = 0xe000_ed04;
    const PENDSVSET: u32 = 1 << 28;
    for (step, comparator) in [(true, false), (false, false), (false, true)] {
        let mut s = program(&[0xbe42]);
        install_handler(&mut s);
        // Keep PendSV pending across the opening boundary so BKPT executes.
        assert!(s.write_register(0, PRIMASK, 1));
        assert_eq!(s.write_memory(ICSR, &PENDSVSET.to_le_bytes()), 4);
        if comparator {
            s.set_breakpoint(PC + 2).unwrap();
        }
        let stop = if step {
            s.halt(0);
            s.single_step(0)
        } else {
            s.run_until_stop(Tick(100))
        };
        assert_eq!(stop, Breakpoint(PC));
        assert_eq!(s.read_register(0, 15), Some(PC));
        assert_eq!(s.read_register(0, XPSR).unwrap() & 0x1ff, 0);
        let mut b = [0; 4];
        assert_eq!(s.read_memory_mut(ICSR, &mut b), 4);
        assert_ne!(u32::from_le_bytes(b) & PENDSVSET, 0);
    }
}
