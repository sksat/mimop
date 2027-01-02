use mimop::board::FaultPolicy;
use mimop::exec_observe::{ExecEvent, NoObserver, RecordingObserver};
use mimop::state::SaveState;
use mimop_rp2350::system::{CpuCore, Rp2350System};

const BASE: u32 = 0x2000_0100;

fn machine() -> Rp2350System {
    let mut sys = Rp2350System::new();
    for (i, word) in [0xf000u16, 0xf802, 0x2001, 0xe7fe, 0x2002, 0x4770]
        .iter()
        .enumerate()
    {
        sys.bus
            .sram_mut()
            .load(BASE + i as u32 * 2, &word.to_le_bytes());
    }
    let CpuCore::Arm(core) = &mut sys.core0 else {
        unreachable!()
    };
    core.reg.set_pc(BASE);
    core.reg.set_sp_main(0x2008_0000);
    sys
}

#[test]
fn bl_return_stream_uses_instruction_start_addresses() {
    let mut sys = machine();
    let mut obs = RecordingObserver::default();
    for _ in 0..4 {
        assert!(sys.step_one_observed(&mut obs));
    }
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 0,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 0,
                pc: BASE + 8,
                tick: 1,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 0,
                pc: BASE + 10,
                tick: 2,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 0,
                pc: BASE + 4,
                tick: 3,
                ticks: 1
            },
        ]
    );
}

#[test]
fn observed_steps_preserve_machine_state() {
    let mut plain = machine();
    let mut observed = machine();
    let mut obs = NoObserver;
    for _ in 0..16 {
        assert_eq!(plain.step_one(), observed.step_one_observed(&mut obs));
    }
    assert_eq!(plain.save_state().unwrap(), observed.save_state().unwrap());
}

#[test]
fn exception_entry_reports_committed_handler_and_return_pc() {
    let mut sys = machine();
    let vtor = 0x2000_4000u32;
    let handler = 0x2000_2000u32;
    sys.bus
        .sram_mut()
        .load(vtor + 8, &(handler | 1u32).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0xe7feu16.to_le_bytes());
    sys.scs0.write(0xd08, vtor);
    sys.scs0.set_nmi_pending(true);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 0,
                ticks: 1
            },
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 2,
                return_pc: BASE + 8,
                handler_pc: handler,
                tick: 1
            },
        ]
    );
}

#[test]
fn push_before_systick_uses_committed_stacked_pc() {
    let mut sys = machine();
    let vtor = 0x2000_4000u32;
    let handler = 0x2000_2000u32;
    sys.bus.sram_mut().load(BASE, &0xb510u16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(vtor + 15 * 4, &(handler | 1).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0xe7feu16.to_le_bytes());
    if let CpuCore::Arm(cpu) = &mut sys.core0 {
        cpu.reg.r[4] = 0x1234_5678;
    }
    sys.scs0.write(0xd08, vtor);
    sys.scs0.write(0xd04, 1 << 26);
    let mut obs = RecordingObserver::default();
    sys.step_one_observed(&mut obs);
    assert_eq!(
        obs.events[1],
        ExecEvent::ExceptionEntry {
            core: 0,
            exception: 15,
            return_pc: BASE + 2,
            handler_pc: handler,
            tick: 1,
        }
    );
}

#[test]
fn exception_return_precedes_pending_entry() {
    let mut sys = machine();
    let vtor = 0x2000_4000u32;
    let handler = 0x2000_2000u32;
    let next = 0x2000_2020u32;
    sys.bus
        .sram_mut()
        .load(vtor + 15 * 4, &(handler | 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(vtor + 14 * 4, &(next | 1).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0x4770u16.to_le_bytes());
    sys.bus.sram_mut().load(next, &0xe7feu16.to_le_bytes());
    sys.scs0.write(0xd08, vtor);
    sys.scs0.write(0xd04, 1 << 26);
    let mut obs = RecordingObserver::default();
    sys.step_one_observed(&mut obs);
    sys.scs0.write(0xd04, 1 << 28);
    sys.step_one_observed(&mut obs);
    assert!(obs.events.windows(2).any(|pair| matches!(pair,
        [ExecEvent::ExceptionReturn { return_pc, .. }, ExecEvent::ExceptionEntry { exception: 14, return_pc: entry_pc, .. }]
            if *return_pc == BASE + 8 && *entry_pc == BASE + 8)));
}

#[test]
fn svc_retires_before_synchronous_exception() {
    let mut sys = machine();
    let vtor = 0x2000_4000;
    let handler = 0x2000_2000;
    sys.bus.sram_mut().load(BASE, &0xdf00u16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(vtor + 11 * 4, &(handler | 1u32).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0xe7feu16.to_le_bytes());
    sys.scs0.write(0xd08, vtor);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 0,
                ticks: 1
            },
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 11,
                return_pc: BASE + 2,
                handler_pc: handler,
                tick: 1
            },
        ]
    );
}

#[test]
fn sleeping_core_enters_exception_without_retiring_an_instruction() {
    let mut sys = machine();
    let vtor = 0x2000_4000;
    let handler = 0x2000_2000;
    sys.bus.sram_mut().load(BASE, &0xbf30u16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(vtor + 8, &(handler | 1u32).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0xe7feu16.to_le_bytes());
    sys.scs0.write(0xd08, vtor);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    sys.scs0.set_nmi_pending(true);
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 0,
                ticks: 1
            },
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 2,
                return_pc: BASE + 2,
                handler_pc: handler,
                tick: 2
            },
        ]
    );
}

#[test]
fn watchdog_reset_discards_both_selected_core_stacks() {
    let mut sys = machine();
    sys.periph
        .sysctrl
        .psm
        .write(8, 1 << 23, mimop_rp_common::write_kind::WriteKind::Normal);
    sys.periph.sysctrl.watchdog.write(
        0,
        1 << 31,
        mimop_rp_common::write_kind::WriteKind::Normal,
        0,
    );
    let mut obs = RecordingObserver::default();
    let _ = sys.step_one_observed(&mut obs);
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE,
                tick: 0,
                ticks: 1
            },
            ExecEvent::CoreReset {
                core: 0,
                // Without a program, the core waits in BOOTSEL mode.
                pc: 0x170,
                tick: 0
            },
            ExecEvent::CoreReset {
                core: 1,
                pc: 0,
                tick: 0
            },
        ]
    );
}

#[test]
fn returning_to_preempted_handler_is_not_an_entry() {
    let mut sys = machine();
    let vtor = 0x2000_4000;
    let systick = 0x2000_2000;
    let nmi = 0x2000_3000;
    sys.bus
        .sram_mut()
        .load(vtor + 15 * 4, &(systick | 1u32).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(vtor + 8, &(nmi | 1u32).to_le_bytes());
    sys.bus.sram_mut().load(systick, &0xe7feu16.to_le_bytes());
    sys.bus.sram_mut().load(nmi, &0x4770u16.to_le_bytes());
    sys.scs0.write(0xd08, vtor);
    sys.scs0.write(0xd04, 1 << 26);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    sys.scs0.set_nmi_pending(true);
    assert!(sys.step_one_observed(&mut obs));
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events
            .iter()
            .filter(|event| matches!(event, ExecEvent::ExceptionEntry { .. }))
            .count(),
        2
    );
}

#[test]
fn sev_wakes_core1_and_both_retire_on_same_tick() {
    let mut sys = machine();
    let c1 = 0x2000_1000;
    sys.bus.sram_mut().load(BASE, &0xbf00u16.to_le_bytes());
    sys.bus.sram_mut().load(BASE + 2, &0xbf40u16.to_le_bytes());
    sys.bus.sram_mut().load(c1, &0xbf20u16.to_le_bytes());
    sys.bus.sram_mut().load(c1 + 2, &0xbf00u16.to_le_bytes());
    sys.launch_core1(c1 | 1, 0x2007_0000, 0x2000_2000);
    sys.scs1.eppb_write(8, 1); // Table 371 LIGHT_SLEEP
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs));
    assert!(sys.is_wfe_sleeping(1));
    obs.events.clear();
    assert!(sys.step_one_observed(&mut obs));
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: BASE + 2,
                tick: 1,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 1,
                pc: c1 + 2,
                tick: 1,
                ticks: 1
            },
        ]
    );
}

#[test]
fn core1_halt_keeps_core0_retirement() {
    let mut sys = machine();
    let c1 = 0x2000_1000;
    sys.bus.sram_mut().load(BASE, &0xbf00u16.to_le_bytes());
    sys.bus.sram_mut().load(c1, &0xde00u16.to_le_bytes());
    sys.launch_core1(c1 | 1, 0x2007_0000, 0x2000_2000);
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    let mut obs = RecordingObserver::default();
    assert!(!sys.step_one_observed(&mut obs));
    assert!(sys.is_halted());
    assert_eq!(
        obs.events,
        [ExecEvent::Retired {
            core: 0,
            pc: BASE,
            tick: 0,
            ticks: 1
        }]
    );
}
