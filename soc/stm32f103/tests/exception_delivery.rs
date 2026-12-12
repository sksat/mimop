mod common;

use essiun_core::time::Tick;
use essiun_stm32f103::system::Stm32f103System;

fn machine() -> Stm32f103System {
    let mut s = common::program(&[0xe7fe]);
    s.bus_mut().load_flash(0x200, &0x3001u16.to_le_bytes());
    s
}

#[test]
fn svc_enters_without_a_tick_for_entry_and_primask_escalates() {
    let mut s = machine();
    s.bus_mut().load_flash(0x100, &0xdf00u16.to_le_bytes());
    assert!(s.step_one());
    assert_eq!(s.current_tick(), Tick(1));
    assert_eq!(s.cpu().pc(), 0x0800_0200);
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 11);

    let mut masked = machine();
    masked.bus_mut().load_flash(0x100, &0xdf00u16.to_le_bytes());
    masked.cpu_mut().primask = true;
    assert!(masked.step_one());
    assert_eq!(masked.snapshot().scs.icsr & 0x1ff, 3);
    assert_ne!(masked.snapshot().scs.hfsr & (1 << 30), 0);
}

#[test]
fn undefined_instruction_delivers_or_escalates_and_policy_halts() {
    use essiun_core::board::FaultPolicy;
    for (enabled, expected) in [(true, 6), (false, 3)] {
        let mut s = machine();
        s.bus_mut().load_flash(0x100, &0xde00u16.to_le_bytes());
        if enabled {
            s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
        }
        assert!(s.step_one());
        assert_eq!(s.snapshot().scs.icsr & 0x1ff, expected);
        assert_ne!(s.snapshot().scs.cfsr & (1 << 16), 0);
        assert_eq!(s.snapshot().scs.hfsr & (1 << 30) != 0, !enabled);
    }
    let mut s = machine();
    s.bus_mut().load_flash(0x100, &0xde00u16.to_le_bytes());
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    assert!(!s.step_one());
    assert!(s.halt_reason().unwrap().contains("CPU error"));
}

#[test]
fn invalid_exc_return_fault_stacks_handler_instruction_pc() {
    let mut s = machine();
    s.bus_mut().load_flash(0x200, &0x4710u16.to_le_bytes());
    s.cpu_mut().r[2] = 0xffff_ffe9;
    s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
    s.cpu_write32(0xe000_e400, 0x0000_0080).unwrap();
    s.cpu_write32(0xe000_e100, 1).unwrap();
    s.cpu_write32(0xe000_e200, 1).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 6);
    assert_ne!(s.snapshot().scs.cfsr & (1 << 18), 0);
    assert_eq!(s.peek(s.cpu().sp_main() + 24, 4), Some(0x0800_0200));
}

#[test]
fn pendsv_is_taken_at_next_boundary_and_returns() {
    let mut s = machine();
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0202);
    assert_eq!(s.cpu().r[0], 1);
    assert_eq!(s.current_tick(), Tick(1));
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0100);
    assert_eq!(s.cpu().sp_main(), 0x2000_5000);
}

#[test]
fn stkalign_sampled_independently_on_entry_and_return() {
    for (entry, exit) in [(0, 0), (512, 512), (512, 0)] {
        let mut s = machine();
        let sp = 0x2000_4ffc;
        s.cpu_mut().set_sp_main(sp);
        if entry != 0 {
            s.cpu_write32(0xe000_ed14, entry).unwrap();
        }
        s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
        assert!(s.step_one());
        let frame = s.cpu().sp_main();
        assert_eq!(frame, sp - 32 - if entry != 0 { 4 } else { 0 });
        assert_eq!(s.peek(frame + 28, 4).unwrap() & 512, entry);
        s.cpu_write32(0xe000_ed14, exit).unwrap();
        assert!(s.step_one());
        assert_eq!(s.cpu().sp_main(), if entry == exit { sp } else { sp - 4 });
    }
}

#[test]
fn observed_svc_retires_before_entry() {
    use essiun_core::exec_observe::{ExecEvent, RecordingObserver};
    let mut sys = common::program(&[0xdf00]);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: 0x0800_0100,
                tick: 0,
                ticks: 1
            },
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 11,
                return_pc: 0x0800_0102,
                handler_pc: 0x0800_0200,
                tick: 1
            }
        ]
    );
}
