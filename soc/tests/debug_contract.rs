use super::{FLASH_END, PC, program};
use essiun_core::{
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
    s.set_fault_policy(essiun_core::board::FaultPolicy::HaltBeforeDelivery);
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
