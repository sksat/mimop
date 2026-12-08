use essiun_core::board::FaultPolicy;
use essiun_core::exec_observe::{ExecEvent, NoObserver, RecordingObserver};
use essiun_core::state::SaveState;
use essiun_rp2040::system::Rp2040System;

const BASE: u32 = 0x2000_0100;

fn machine() -> Rp2040System {
    let mut sys = Rp2040System::new();
    for (i, word) in [0xf000u16, 0xf802, 0x2001, 0xe7fe, 0x2002, 0x4770]
        .iter()
        .enumerate()
    {
        sys.bus
            .sram_mut()
            .load(BASE + i as u32 * 2, &word.to_le_bytes());
    }
    sys.core0.cpu.pc = BASE;
    sys.core0.cpu.sp_main = 0x2004_2000;
    sys
}

#[test]
fn bl_return_stream_uses_instruction_start_addresses() {
    let mut sys = machine();
    let mut obs = RecordingObserver::default();
    for _ in 0..4 {
        assert!(sys.step_one_observed(&mut obs).is_some());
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
    let handler = 0x2000_0200u32;
    sys.bus
        .sram_mut()
        .load(0x2000_003c, &(handler | 1u32).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0xe7feu16.to_le_bytes());
    sys.core0.scs.write(0xe000_ed08, 0x2000_0000, 0);
    sys.core0
        .scs
        .scb
        .set_pending(essiun_cortex_m::v6m::scs::Exception::SysTick);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs).is_some());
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
                exception: 15,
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
    let handler = 0x2000_0200u32;
    sys.bus.sram_mut().load(BASE, &0xb510u16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x2000_003c, &(handler | 1).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0xe7feu16.to_le_bytes());
    sys.core0.cpu.r[4] = 0x1234_5678;
    sys.core0.scs.write(0xe000_ed08, 0x2000_0000, 0);
    sys.core0
        .scs
        .scb
        .set_pending(essiun_cortex_m::v6m::scs::Exception::SysTick);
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
    let handler = 0x2000_0200u32;
    let next = 0x2000_0220u32;
    sys.bus
        .sram_mut()
        .load(0x2000_003c, &(handler | 1).to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x2000_0038, &(next | 1).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0x4770u16.to_le_bytes());
    sys.bus.sram_mut().load(next, &0xe7feu16.to_le_bytes());
    sys.core0.scs.write(0xe000_ed08, 0x2000_0000, 0);
    sys.core0
        .scs
        .scb
        .set_pending(essiun_cortex_m::v6m::scs::Exception::SysTick);
    let mut obs = RecordingObserver::default();
    sys.step_one_observed(&mut obs);
    sys.core0
        .scs
        .scb
        .set_pending(essiun_cortex_m::v6m::scs::Exception::PendSv);
    sys.step_one_observed(&mut obs);
    assert!(obs.events.windows(2).any(|pair| matches!(pair,
        [ExecEvent::ExceptionReturn { return_pc, .. }, ExecEvent::ExceptionEntry { exception: 14, return_pc: entry_pc, .. }]
            if *return_pc == BASE + 8 && *entry_pc == BASE + 8)));
}

#[test]
fn contended_core1_instruction_retires_on_retry_only() {
    let mut sys = Rp2040System::new();
    let c0 = 0x2000_0000;
    let c1 = 0x2000_1000;
    for (i, word) in [0x6008u16, 0xe7fe].iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(c0 + i as u32 * 2, &word.to_le_bytes());
    }
    for (i, word) in [0x601au16, 0xe7fe].iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(c1 + i as u32 * 2, &word.to_le_bytes());
    }
    sys.core0.cpu.pc = c0;
    sys.core0.cpu.sp_main = 0x2004_2000;
    sys.core0.cpu.r[0] = 0xaa;
    sys.core0.cpu.r[1] = 0x2000_2000;
    sys.launch_core1(c1, 0x2004_1000, 0x1000_0000);
    sys.core1.cpu.r[2] = 0xbb;
    sys.core1.cpu.r[3] = 0x2000_2010;
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs).is_some());
    assert!(sys.step_one_observed(&mut obs).is_some());
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: c0,
                tick: 0,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 0,
                pc: c0 + 2,
                tick: 1,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 1,
                pc: c1,
                tick: 1,
                ticks: 1
            },
        ]
    );
}

#[test]
fn sleeping_core_enters_exception_without_retiring_an_instruction() {
    let mut sys = machine();
    let handler = 0x2000_0200;
    sys.bus.sram_mut().load(BASE, &0xbf30u16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x2000_003c, &(handler | 1u32).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0xe7feu16.to_le_bytes());
    sys.core0.scs.write(0xe000_ed08, 0x2000_0000, 0);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs).is_some());
    sys.core0
        .scs
        .scb
        .set_pending(essiun_cortex_m::v6m::scs::Exception::SysTick);
    assert!(sys.step_one_observed(&mut obs).is_some());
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
                exception: 15,
                return_pc: BASE + 2,
                handler_pc: handler,
                tick: 2
            },
        ]
    );
}

#[test]
fn self_branch_retires_before_irq_with_same_return_pc() {
    let mut sys = machine();
    let handler = 0x2000_0200;
    sys.bus.sram_mut().load(BASE, &0xe7feu16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x2000_003c, &(handler | 1u32).to_le_bytes());
    sys.bus.sram_mut().load(handler, &0xe7feu16.to_le_bytes());
    sys.core0.scs.write(0xe000_ed08, 0x2000_0000, 0);
    sys.core0
        .scs
        .scb
        .set_pending(essiun_cortex_m::v6m::scs::Exception::SysTick);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs).is_some());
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
                exception: 15,
                return_pc: BASE,
                handler_pc: handler,
                tick: 1
            },
        ]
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
    sys.launch_core1(c1, 0x2004_1000, 0x1000_0000);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs).is_some());
    assert!(sys.core1.is_sleeping());
    obs.events.clear();
    assert!(sys.step_one_observed(&mut obs).is_some());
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
                pc: c1,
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
    sys.bus.sram_mut().load(c1, &0x6808u16.to_le_bytes());
    sys.launch_core1(c1, 0x2004_1000, 0x1000_0000);
    sys.core1.cpu.r[1] = 0xf000_0000;
    sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    let mut obs = RecordingObserver::default();
    let _ = sys.step_one_observed(&mut obs);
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
