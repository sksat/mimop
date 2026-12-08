use essiun_atmega328p::system::Atmega328pSystem;
use essiun_core::exec_observe::{ExecEvent, NoObserver, RecordingObserver};
use essiun_core::state::SaveState;

fn machine() -> Atmega328pSystem {
    let mut sys = Atmega328pSystem::new();
    let code: [u16; 9] = [
        0xe000, 0x1000, 0x940c, 0x0006, 0x940c, 0x0007, 0x0000, 0xcfff, 0x0000,
    ];
    for (i, word) in code.iter().enumerate() {
        sys.load_flash(i * 2, &word.to_le_bytes());
    }
    sys
}

#[test]
fn retired_stream_has_byte_pcs_and_instruction_cycles() {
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
                pc: 0,
                tick: 0,
                ticks: 1
            },
            ExecEvent::Retired {
                core: 0,
                pc: 2,
                tick: 1,
                ticks: 3
            },
            ExecEvent::Retired {
                core: 0,
                pc: 8,
                tick: 4,
                ticks: 3
            },
            ExecEvent::Retired {
                core: 0,
                pc: 14,
                tick: 7,
                ticks: 2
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
fn interrupt_entry_reports_vector_and_byte_return_pc() {
    let mut sys = Atmega328pSystem::new();
    sys.load_flash(0, &0x0000u16.to_le_bytes());
    sys.load_flash(4, &0x9518u16.to_le_bytes());
    sys.cpu.sp = 0x08ff;
    sys.cpu
        .set_flag(essiun_atmega328p::cpu::state::SREG_I, true);
    sys.extint.io_write(0x3d, 1);
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs).is_some());
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: 0,
                tick: 0,
                ticks: 1
            },
            ExecEvent::ExceptionEntry {
                core: 0,
                exception: 1,
                return_pc: 2,
                handler_pc: 4,
                tick: 1
            },
        ]
    );
}

#[test]
fn reti_reports_committed_return() {
    let mut sys = Atmega328pSystem::new();
    sys.load_flash(0, &0x0000u16.to_le_bytes());
    sys.load_flash(4, &0x9518u16.to_le_bytes());
    sys.cpu.sp = 0x08ff;
    sys.cpu
        .set_flag(essiun_atmega328p::cpu::state::SREG_I, true);
    sys.extint.io_write(0x3d, 1);
    let mut obs = RecordingObserver::default();
    sys.step_one_observed(&mut obs);
    sys.step_one_observed(&mut obs);
    assert_eq!(
        obs.events.last(),
        Some(&ExecEvent::ExceptionReturn {
            core: 0,
            return_pc: 2,
            tick: 9,
        })
    );
}

#[test]
fn watchdog_reset_reports_new_reset_pc() {
    let mut sys = machine();
    sys.wdt.force_pending_reset_for_test();
    let mut obs = RecordingObserver::default();
    assert!(sys.step_one_observed(&mut obs).is_some());
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: 0,
                tick: 0,
                ticks: 1
            },
            ExecEvent::CoreReset {
                core: 0,
                pc: 0,
                tick: 1
            },
        ]
    );
}

#[test]
fn call_and_return_keep_byte_addresses_and_cycle_counts() {
    let mut sys = Atmega328pSystem::new();
    sys.cpu.sp = 0x08ff;
    for (word_pc, insn) in [(0, 0xd002u16), (1, 0x0000), (3, 0x9508)] {
        sys.load_flash(word_pc * 2, &insn.to_le_bytes());
    }
    let mut obs = RecordingObserver::default();
    for _ in 0..3 {
        assert!(sys.step_one_observed(&mut obs).is_some());
    }
    assert_eq!(
        obs.events,
        [
            ExecEvent::Retired {
                core: 0,
                pc: 0,
                tick: 0,
                ticks: 3
            },
            ExecEvent::Retired {
                core: 0,
                pc: 6,
                tick: 3,
                ticks: 4
            },
            ExecEvent::Retired {
                core: 0,
                pc: 2,
                tick: 7,
                ticks: 1
            },
        ]
    );
}
