mod common;

use essiun_core::time::Tick;
use essiun_stm32h743::system::Stm32h743System;

fn machine() -> Stm32h743System {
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

#[test]
fn usart3_and_systick_priority() {
    use essiun_stm32h743::usart::UsartId::Usart3;
    for (priority, first) in [(0x3f, 55), (0x4f, 15)] {
        let mut s = machine();
        common::serial(&mut s, 37);
        s.cpu_write32(0xe000_e104, 128).unwrap();
        s.cpu_write32(0xe000_e424, priority << 24).unwrap();
        s.cpu_write32(0xe000_ed20, 0x40000000).unwrap();
        s.cpu_write32(0xe000_ed04, 1 << 26).unwrap();
        s.bus_mut().usart_mut(Usart3).inject_rx(65, Tick(0));
        assert!(s.step_one());
        assert_eq!(s.cpu().exception_number, first);
        if first == 55 {
            assert_eq!(s.cpu_read32(common::U + 36), Ok(65));
        }
        assert!(s.step_one());
        assert!(s.step_one());
        assert_eq!(s.cpu().exception_number, 70 - first);
    }
}
